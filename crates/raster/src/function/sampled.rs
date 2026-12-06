use omnidoc_pdf::{Document, Object};

use super::{
    clamp, clamp_to_range, dict_int, float_array, interp, object_int, require_float_array, Error,
};

/// Type 0: a table of samples with multilinear interpolation.
#[derive(Debug, Clone)]
pub(crate) struct Sampled {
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
    /// The dimensions with more than one sample, in order. A dimension of
    /// size 1 has one corner, so the interpolation runs over the `2^k`
    /// corners of these `k` dimensions only, not the `2^m` of all.
    active: Vec<usize>,
}

impl Sampled {
    pub(crate) fn parse(doc: &Document, obj: &Object) -> Result<Self, Error> {
        let Object::Stream(stream) = doc.resolve(obj) else {
            return Err(Error::NotStream(0));
        };
        let dict = &stream.dict;

        let domain = require_float_array(doc, dict, "Domain")?;
        let range = require_float_array(doc, dict, "Range")?;
        if domain.len() % 2 != 0 || range.len() % 2 != 0 {
            return Err(Error::OddDomainRange {
                domain: domain.len(),
                range: range.len(),
            });
        }
        let (m, n) = (domain.len() / 2, range.len() / 2);

        let size_arr = doc.get_array(dict.get("Size")).unwrap_or_default();
        if size_arr.len() != m {
            return Err(Error::Length {
                kind: 0,
                key: "Size",
                len: size_arr.len(),
                want: m,
            });
        }
        let mut size = Vec::with_capacity(m);
        for (i, e) in size_arr.iter().enumerate() {
            match object_int(doc, e).filter(|&s| s >= 1) {
                Some(s) => size.push(s),
                None => return Err(Error::Size(i)),
            }
        }

        let bps = dict_int(doc, dict, "BitsPerSample")
            .filter(|b| matches!(b, 1 | 2 | 4 | 8 | 12 | 16 | 24 | 32));
        let Some(bps) = bps else {
            return Err(Error::BitsPerSample);
        };
        let bps = bps as usize;

        let encode = match float_array(doc, dict.get("Encode")) {
            Some(e) => e,
            None => size.iter().flat_map(|&s| [0.0, (s - 1) as f64]).collect(),
        };
        if encode.len() != 2 * m {
            return Err(Error::Length {
                kind: 0,
                key: "Encode",
                len: encode.len(),
                want: 2 * m,
            });
        }
        let decode = float_array(doc, dict.get("Decode")).unwrap_or_else(|| range.clone());
        if decode.len() != 2 * n {
            return Err(Error::Length {
                kind: 0,
                key: "Decode",
                len: decode.len(),
                want: 2 * n,
            });
        }

        let (data, _) = doc
            .decoded_stream(&stream)
            .map_err(|source| Error::Stream { kind: 0, source })?;

        // The sample count comes from the file. A count that overflows, or
        // that the data cannot hold, is an error before the allocation.
        let count = size
            .iter()
            .try_fold(n as u64, |acc, &s| acc.checked_mul(s as u64))
            .filter(|&c| {
                c.checked_mul(bps as u64)
                    .is_some_and(|bits| bits <= data.len() as u64 * 8)
            });
        let Some(count) = count else {
            return Err(Error::ShortSamples(bps));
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
        let active = (0..size.len()).filter(|&i| size[i] > 1).collect();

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
            active,
        })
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

        // Multilinear interpolation over the corners of the cell. A
        // dimension of size 1 has its index 0 and a weight of exactly 1, so
        // it adds nothing to the base or the weight.
        let mut raw = vec![0.0f64; self.n];
        let corners = 1u64.checked_shl(self.active.len() as u32).unwrap_or(0);
        for c in 0..corners {
            let mut weight = 1.0;
            let mut base = 0;
            for (bit, &i) in self.active.iter().enumerate() {
                let upper = (c >> bit) & 1 == 1;
                weight *= if upper { frac[i] } else { 1.0 - frac[i] };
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A function of one output with 8-bit samples, the domain `[0 1]` in
    /// each input and the default encode.
    fn sampled(size: Vec<usize>, samples: Vec<u32>) -> Sampled {
        let m = size.len();
        let strides = size
            .iter()
            .scan(1usize, |stride, &s| {
                let this = *stride;
                *stride *= s;
                Some(this)
            })
            .collect();
        Sampled {
            domain: [0.0, 1.0].repeat(m),
            range: vec![0.0, 1.0],
            encode: size.iter().flat_map(|&s| [0.0, (s - 1) as f64]).collect(),
            decode: vec![0.0, 1.0],
            n: 1,
            samples,
            max_val: 255.0,
            strides,
            active: (0..m).filter(|&i| size[i] > 1).collect(),
            size,
        }
    }

    #[test]
    fn size_one_dimensions_add_no_corners() {
        // 40 inputs, one of them with 2 samples: 2 corners, not 2^40.
        let mut size = vec![1; 40];
        size[17] = 2;
        let f = sampled(size, vec![0, 255]);
        let mut input = vec![0.3; 40];
        input[17] = 0.25;
        assert_eq!(f.eval(&input), [0.25]);
        // 70 inputs of size 1: one corner (the shift of 2^70 overflows).
        let f = sampled(vec![1; 70], vec![255]);
        assert_eq!(f.eval(&[0.5; 70]), [1.0]);
    }

    #[test]
    fn size_one_dimension_between_two_others() {
        // Inputs of size 2, 1 and 2: the corners of the first and the third.
        let f = sampled(vec![2, 1, 2], vec![0, 100, 200, 255]);
        assert_eq!(f.eval(&[0.0, 0.7, 0.0]), [0.0]);
        assert_eq!(f.eval(&[1.0, 0.7, 0.0]), [100.0 / 255.0]);
        assert_eq!(f.eval(&[0.0, 0.2, 1.0]), [200.0 / 255.0]);
        assert_eq!(f.eval(&[1.0, 0.2, 1.0]), [1.0]);
        let mid = f.eval(&[0.5, 0.0, 0.5])[0];
        assert!((mid - (0.0 + 100.0 + 200.0 + 255.0) / 4.0 / 255.0).abs() < 1e-12);
    }
}
