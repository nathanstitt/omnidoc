use omnidoc_pdf::{Document, Object};

use crate::{
    clamp, clamp_to_range, dict_int, err, float_array, interp, object_int, require_float_array,
    Error,
};

/// Type 0: a table of samples with multilinear interpolation.
#[derive(Debug, Clone)]
pub struct Sampled {
    /// 2m values.
    domain: Vec<f64>,
    /// 2n values.
    range: Vec<f64>,
    /// The number of samples in each of the m input dimensions.
    size: Vec<usize>,
    /// 2m values.
    encode: Vec<f64>,
    /// 2n values.
    decode: Vec<f64>,
    n: usize,
    /// The table: `total * n` values in `[0, 2^bps - 1]`. The first
    /// dimension changes fastest.
    samples: Vec<u32>,
    /// `2^bps - 1`.
    max_val: f64,
    /// The stride of each dimension, in samples (not components).
    strides: Vec<usize>,
}

impl Sampled {
    pub(crate) fn parse(doc: &Document, obj: &Object) -> Result<Self, Error> {
        let Object::Stream(stream) = doc.resolve(obj) else {
            return err("Type 0 must be a stream");
        };
        let dict = &stream.dict;

        let domain = require_float_array(doc, dict, "Domain")?;
        let range = require_float_array(doc, dict, "Range")?;
        if domain.len() % 2 != 0 || range.len() % 2 != 0 {
            return err(format!(
                "Type 0 /Domain ({}) or /Range ({}) malformed",
                domain.len(),
                range.len()
            ));
        }
        let (m, n) = (domain.len() / 2, range.len() / 2);

        let size_arr = doc.get_array(dict.get("Size")).filter(|a| a.len() == m);
        let Some(size_arr) = size_arr else {
            return err(format!("Type 0 /Size does not have m={m} entries"));
        };
        let mut size = Vec::with_capacity(m);
        for (i, e) in size_arr.iter().enumerate() {
            match object_int(doc, e).filter(|&s| s >= 1) {
                Some(s) => size.push(s),
                None => return err(format!("Type 0 /Size[{i}] invalid")),
            }
        }

        let bps = dict_int(doc, dict, "BitsPerSample")
            .filter(|b| matches!(b, 1 | 2 | 4 | 8 | 12 | 16 | 24 | 32));
        let Some(bps) = bps else {
            return err("Type 0 invalid /BitsPerSample");
        };
        let bps = bps as usize;

        let encode = match float_array(doc, dict.get("Encode")) {
            Some(e) => e,
            None => size.iter().flat_map(|&s| [0.0, (s - 1) as f64]).collect(),
        };
        if encode.len() != 2 * m {
            return err(format!(
                "Type 0 /Encode has {} values, want 2m={}",
                encode.len(),
                2 * m
            ));
        }
        let decode = float_array(doc, dict.get("Decode")).unwrap_or_else(|| range.clone());
        if decode.len() != 2 * n {
            return err(format!(
                "Type 0 /Decode has {} values, want 2n={}",
                decode.len(),
                2 * n
            ));
        }

        let (data, _) = doc
            .decoded_stream(&stream)
            .map_err(|e| Error::stream("Type 0 decode stream", e))?;

        // The sample count comes from the file. Go multiplies with wraparound
        // and allocates the table before it reads; a count that the data
        // cannot hold is an error there also ("too short"), or a panic for a
        // wrapped count. Here it is an error before the allocation.
        let count = size
            .iter()
            .try_fold(n as u64, |acc, &s| acc.checked_mul(s as u64))
            .filter(|&c| {
                c.checked_mul(bps as u64)
                    .is_some_and(|bits| bits <= data.len() as u64 * 8)
            });
        let Some(count) = count else {
            return err(format!(
                "Type 0 sample data too short for the samples at {bps} bits"
            ));
        };
        let size: Vec<usize> = size.into_iter().map(|s| s as usize).collect();

        let mut bit_pos = 0usize;
        let samples = (0..count)
            .map(|_| {
                (0..bps).fold(0u32, |v, _| {
                    let bit = (data[bit_pos / 8] >> (7 - bit_pos % 8)) & 1;
                    bit_pos += 1;
                    v << 1 | u32::from(bit)
                })
            })
            .collect();

        let strides = size
            .iter()
            .scan(1usize, |stride, &s| {
                let this = *stride;
                *stride *= s;
                Some(this)
            })
            .collect();

        Ok(Sampled {
            domain,
            range,
            size,
            encode,
            decode,
            n,
            samples,
            max_val: ((1u64 << bps) - 1) as f64,
            strides,
        })
    }

    pub(crate) fn num_outputs(&self) -> usize {
        self.n
    }

    pub(crate) fn eval(&self, input: &[f64]) -> Vec<f64> {
        let m = self.size.len();
        // For each dimension: the lower grid index and the fraction to the
        // next index.
        let mut lo = vec![0usize; m];
        let mut frac = vec![0.0f64; m];
        for i in 0..m {
            let (d0, d1) = (self.domain[2 * i], self.domain[2 * i + 1]);
            let x = clamp(input.get(i).copied().unwrap_or(d0), d0, d1);
            let last = self.size[i] - 1;
            let e = clamp(
                interp(x, d0, d1, self.encode[2 * i], self.encode[2 * i + 1]),
                0.0,
                last as f64,
            );
            // `as` maps NaN to 0. Keep one index of room for the upper
            // corner, but not in a dimension of size 1.
            let mut l = e as usize;
            if l >= last {
                l = last.saturating_sub(1);
            }
            lo[i] = l;
            frac[i] = if self.size[i] == 1 { 0.0 } else { e - l as f64 };
        }

        // Multilinear interpolation over the 2^m corners of the cell.
        let mut raw = vec![0.0f64; self.n];
        let corners = 1u64.checked_shl(m as u32).unwrap_or(0);
        'corners: for c in 0..corners {
            let mut weight = 1.0;
            let mut base = 0;
            for i in 0..m {
                let upper = (c >> i) & 1 == 1;
                if upper {
                    if self.size[i] == 1 {
                        continue 'corners;
                    }
                    weight *= frac[i];
                } else {
                    weight *= 1.0 - frac[i];
                }
                base += (lo[i] + usize::from(upper)) * self.strides[i];
            }
            if weight == 0.0 {
                continue;
            }
            let off = base * self.n;
            for (r, &s) in raw.iter_mut().zip(&self.samples[off..off + self.n]) {
                *r += weight * f64::from(s);
            }
        }

        let mut out: Vec<f64> = raw
            .iter()
            .zip(self.decode.chunks_exact(2))
            .map(|(&r, d)| interp(r / self.max_val, 0.0, 1.0, d[0], d[1]))
            .collect();
        clamp_to_range(&mut out, Some(&self.range));
        out
    }
}
