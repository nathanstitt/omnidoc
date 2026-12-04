package omnidoc

// Differential cases for the Rust image header readers and gzip reader
// (rust/crates/omnidoc image_config.rs, gzip.rs): Go image.DecodeConfig and
// gzip.NewReader + io.ReadAll on crafted inputs.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordImageConfig

import (
	"bytes"
	"compress/gzip"
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"hash/crc32"
	"image"
	"image/color"
	"image/gif"
	"image/jpeg"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func pngChunk(typ string, data []byte) []byte {
	var b bytes.Buffer
	_ = binary.Write(&b, binary.BigEndian, uint32(len(data)))
	b.WriteString(typ)
	b.Write(data)
	_ = binary.Write(&b, binary.BigEndian, crc32.ChecksumIEEE(append([]byte(typ), data...)))
	return b.Bytes()
}

func pngFile(chunks ...[]byte) []byte {
	return append([]byte("\x89PNG\r\n\x1a\n"), bytes.Join(chunks, nil)...)
}

func ihdr(w, h uint32, depth, ct, comp, filter, interlace byte) []byte {
	b := make([]byte, 13)
	binary.BigEndian.PutUint32(b[0:], w)
	binary.BigEndian.PutUint32(b[4:], h)
	b[8], b[9], b[10], b[11], b[12] = depth, ct, comp, filter, interlace
	return pngChunk("IHDR", b)
}

func riffFile(chunks ...[]byte) []byte {
	body := append([]byte("WEBP"), bytes.Join(chunks, nil)...)
	var b bytes.Buffer
	b.WriteString("RIFF")
	_ = binary.Write(&b, binary.LittleEndian, uint32(len(body)))
	b.Write(body)
	return b.Bytes()
}

func riffChunk(id string, data []byte) []byte {
	var b bytes.Buffer
	b.WriteString(id)
	_ = binary.Write(&b, binary.LittleEndian, uint32(len(data)))
	b.Write(data)
	if len(data)%2 == 1 {
		b.WriteByte(0)
	}
	return b.Bytes()
}

func imageConfigInputs(t *testing.T, root string) [][]byte {
	var in [][]byte
	add := func(b ...[]byte) { in = append(in, b...) }
	prefixes := func(b []byte, upto int) {
		for n := 0; n <= min(upto, len(b)); n++ {
			add(b[:n])
		}
	}
	// PNG.
	idat := pngChunk("IDAT", []byte{1, 2, 3})
	plte := pngChunk("PLTE", []byte{1, 2, 3, 4, 5, 6})
	add(
		pngFile(ihdr(3, 2, 8, 2, 0, 0, 0), idat),
		pngFile(ihdr(3, 2, 8, 2, 0, 0, 1), idat),
		pngFile(ihdr(3, 2, 8, 2, 0, 0, 2), idat),
		pngFile(ihdr(3, 2, 8, 2, 1, 0, 0), idat),
		pngFile(ihdr(3, 2, 8, 2, 0, 1, 0), idat),
		pngFile(ihdr(0, 2, 8, 2, 0, 0, 0), idat),
		pngFile(ihdr(3, 0x80000000, 8, 2, 0, 0, 0), idat),
		pngFile(ihdr(3, 2, 7, 2, 0, 0, 0), idat),
		pngFile(ihdr(3, 2, 16, 3, 0, 0, 0), idat),
		pngFile(pngChunk("tEXt", []byte("a\x00b")), ihdr(3, 2, 8, 0, 0, 0, 0), idat),
		pngFile(pngChunk("IDAT", nil), ihdr(3, 2, 8, 0, 0, 0, 0)),
		pngFile(pngChunk("IEND", nil)),
		pngFile(pngChunk("PLTE", []byte{1, 2, 3})),
		pngFile(pngChunk("tRNS", []byte{1, 2})),
		pngFile(ihdr(3, 2, 8, 3, 0, 0, 0), idat),
		pngFile(ihdr(3, 2, 8, 3, 0, 0, 0), plte, idat),
		pngFile(ihdr(3, 2, 8, 3, 0, 0, 0), plte, pngChunk("tRNS", []byte{9}), idat),
		pngFile(ihdr(3, 2, 8, 3, 0, 0, 0), plte, pngChunk("tRNS", make([]byte, 257))),
		pngFile(ihdr(3, 2, 8, 3, 0, 0, 0), pngChunk("tRNS", []byte{9})),
		pngFile(ihdr(3, 2, 8, 3, 0, 0, 0), pngChunk("PLTE", []byte{1, 2, 3, 4})),
		pngFile(ihdr(3, 2, 1, 3, 0, 0, 0), pngChunk("PLTE", make([]byte, 9))),
		pngFile(ihdr(3, 2, 8, 3, 0, 0, 0), pngChunk("PLTE", nil)),
		pngFile(ihdr(3, 2, 8, 0, 0, 0, 0), plte),
		pngFile(ihdr(3, 2, 8, 2, 0, 0, 0), plte, idat),
		pngFile(ihdr(3, 2, 8, 0, 0, 0, 0), pngChunk("tRNS", []byte{0, 1}), idat),
		pngFile(ihdr(3, 2, 8, 0, 0, 0, 0), pngChunk("tRNS", []byte{0, 1, 2})),
		pngFile(ihdr(3, 2, 8, 2, 0, 0, 0), pngChunk("tRNS", make([]byte, 6))),
		pngFile(ihdr(3, 2, 8, 2, 0, 0, 0), pngChunk("tRNS", make([]byte, 5))),
		pngFile(ihdr(3, 2, 8, 6, 0, 0, 0), pngChunk("tRNS", make([]byte, 6))),
		pngFile(ihdr(3, 2, 8, 3, 0, 0, 0), pngChunk("zzZz", make([]byte, 5000)), plte, idat),
		pngFile(ihdr(3, 2, 8, 3, 0, 0, 0), []byte("\x80\x00\x00\x00abcd")),
		append(pngFile(ihdr(3, 2, 8, 0, 0, 0, 0)), 0),
	)
	{
		b := pngFile(ihdr(3, 2, 8, 3, 0, 0, 0), plte, pngChunk("tRNS", []byte{9}), idat)
		prefixes(b, len(b))
		for i := 8; i < len(b); i += 3 {
			c := bytes.Clone(b)
			c[i] ^= 0x41
			add(c)
		}
	}
	// JPEG.
	gray := image.NewGray(image.Rect(0, 0, 9, 5))
	var jg, jc bytes.Buffer
	_ = jpeg.Encode(&jg, gray, nil)
	_ = jpeg.Encode(&jc, image.NewRGBA(image.Rect(0, 0, 11, 6)), nil)
	sof := func(prec byte, h, w uint16, comps ...[3]byte) []byte {
		b := []byte{0xff, 0xc0, 0, 0, prec, byte(h >> 8), byte(h), byte(w >> 8), byte(w), byte(len(comps))}
		for _, c := range comps {
			b = append(b, c[:]...)
		}
		binary.BigEndian.PutUint16(b[2:], uint16(len(b)-2))
		return b
	}
	soi, sos, eoi := []byte{0xff, 0xd8}, []byte{0xff, 0xda, 0, 2}, []byte{0xff, 0xd9}
	jfif := []byte("\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00")
	cat := func(parts ...[]byte) []byte { return bytes.Join(parts, nil) }
	c3 := func(a, b, c byte) [][3]byte { return [][3]byte{{1, a, 0}, {2, b, 1}, {3, c, 1}} }
	add(
		jg.Bytes(), jc.Bytes(),
		cat(soi, jfif, sof(8, 5, 7, [3]byte{1, 0x11, 0})),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x11, 0})),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x11, 0}), sos),
		cat(soi, sof(8, 5, 0, [3]byte{1, 0x11, 0}), sos),
		cat(soi, sof(12, 5, 7, [3]byte{1, 0x11, 0}), sos),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x11, 4}), sos),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x51, 0}), sos),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x31, 0}), sos),
		cat(soi, sof(8, 5, 7, c3(0x22, 0x11, 0x11)...), sos),
		cat(soi, sof(8, 5, 7, c3(0x22, 0x21, 0x13)...), sos),
		cat(soi, sof(8, 5, 7, c3(0x42, 0x31, 0x11)...), sos),
		cat(soi, sof(8, 5, 7, c3(0x22, 0x44, 0x11)...), sos),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x11, 0}, [3]byte{1, 0x11, 0}, [3]byte{3, 0x11, 0}), sos),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x22, 0}, [3]byte{2, 0x11, 0}, [3]byte{3, 0x11, 0}, [3]byte{4, 0x22, 0}), sos),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x22, 0}, [3]byte{2, 0x11, 0}, [3]byte{3, 0x11, 0}, [3]byte{4, 0x11, 0}), sos),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x21, 0}, [3]byte{2, 0x11, 0}, [3]byte{3, 0x11, 0}, [3]byte{4, 0x21, 0}), sos),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x11, 0}, [3]byte{2, 0x12, 0}, [3]byte{3, 0x11, 0}, [3]byte{4, 0x11, 0}), sos),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x11, 0}, [3]byte{2, 0x11, 0}), sos),
		cat(soi, sof(8, 5, 7, [3]byte{1, 0x11, 0}), sof(8, 5, 7, [3]byte{1, 0x11, 0}), sos),
		cat(soi, []byte{0xff, 0xc0, 0, 9, 8, 0, 5, 0, 7, 2, 1, 0x11, 0}, sos),
		cat(soi, []byte{0, 1, 2}, sof(8, 5, 7, [3]byte{1, 0x11, 0}), sos),
		cat(soi, []byte{0xff, 0, 0xff, 0xff, 0xff}, sof(8, 5, 7, [3]byte{1, 0x11, 0}), sos),
		cat(soi, []byte{0xff, 0xd3}, sof(8, 5, 7, [3]byte{1, 0x11, 0}), sos),
		cat(soi, []byte{0xff, 0xd7}, sof(8, 5, 7, [3]byte{1, 0x11, 0}), sos),
		cat(soi, []byte{0xff, 0xd0}, sof(8, 5, 7, [3]byte{1, 0x11, 0}), sos),
		cat(soi, []byte{0xff, 0x01, 0, 2}, sos),
		cat(soi, []byte{0xff, 0xc3, 0, 2}, sos),
		cat(soi, []byte{0xff, 0xfe, 0, 1}, sos),
		cat(soi, []byte{0xff, 0xfe, 0, 5, 1, 2, 3}, sof(8, 5, 7, [3]byte{1, 0x11, 0}), sos),
		cat(soi, []byte{0xff, 0xe0, 0, 4, 1, 2}, sof(8, 5, 7, [3]byte{1, 0x11, 0}), sos),
		cat(soi, eoi),
		cat(soi, sos),
		[]byte{0xff, 0xd8, 0xff},
	)
	prefixes(cat(soi, jfif, []byte{0xff, 0xc4, 0, 4, 1, 2}, sof(8, 5, 7, c3(0x22, 0x11, 0x11)...), sos), 60)
	// GIF.
	var gb bytes.Buffer
	_ = gif.Encode(&gb, image.NewPaletted(image.Rect(0, 0, 5, 3), color.Palette{color.Black, color.White}), nil)
	prefixes(gb.Bytes(), 30)
	add([]byte("GIF80a\x05\x00\x03\x00\x00\x00\x00"), []byte("GIF87a\x00\x00\x03\x00\x00\x00\x00"))
	// WebP.
	vp8 := func(key bool, w, h uint16, sync byte) []byte {
		b0 := byte(0)
		if !key {
			b0 = 1
		}
		return []byte{b0, 0, 0, 0x9d, 0x01, sync, byte(w), byte(w >> 8), byte(h), byte(h >> 8)}
	}
	vp8x := func(flags byte, w, h uint32) []byte {
		return []byte{flags, 0, 0, 0, byte(w - 1), byte((w - 1) >> 8), byte((w - 1) >> 16), byte(h - 1), byte((h - 1) >> 8), byte((h - 1) >> 16)}
	}
	vp8l := func(magic byte, w, h uint32, version uint32) []byte {
		v := (w - 1) | (h-1)<<14 | version<<29
		return []byte{magic, byte(v), byte(v >> 8), byte(v >> 16), byte(v >> 24)}
	}
	add(
		riffFile(riffChunk("VP8 ", vp8(true, 17, 9, 0x2a))),
		riffFile(riffChunk("VP8 ", vp8(false, 17, 9, 0x2a))),
		riffFile(riffChunk("VP8 ", vp8(true, 17, 9, 0x2b))),
		riffFile(riffChunk("VP8 ", vp8(true, 17, 9, 0x2a)[:5])),
		riffFile(riffChunk("VP8 ", vp8(true, 17, 9, 0x2a)[:2])),
		riffFile(riffChunk("VP8L", vp8l(0x2f, 20, 30, 0))),
		riffFile(riffChunk("VP8L", vp8l(0x2f, 20, 30, 1))),
		riffFile(riffChunk("VP8L", vp8l(0x2e, 20, 30, 0))),
		riffFile(riffChunk("VP8L", vp8l(0x2f, 20, 30, 0)[:3])),
		riffFile(riffChunk("VP8X", vp8x(0, 300, 200))),
		riffFile(riffChunk("VP8X", vp8x(2, 300, 200))),
		riffFile(riffChunk("VP8X", vp8x(0x10, 1<<24, 1<<24))),
		riffFile(riffChunk("VP8X", vp8x(0, 300, 200)[:9])),
		riffFile(riffChunk("ALPH", []byte{1})),
		riffFile(riffChunk("ICCP", []byte{1, 2, 3}), riffChunk("VP8L", vp8l(0x2f, 4, 5, 0))),
		riffFile(riffChunk("ICCP", []byte{1, 2, 3})),
		riffFile(),
		[]byte("RIFF\x10\x00\x00\x00WEBPICCP\x03\x00\x00\x00abc"),
		[]byte("RIFF\x0f\x00\x00\x00WEBPICCP\x03\x00\x00\x00abc"),
		[]byte("RIFF\x40\x00\x00\x00WEBPICCP\x09\x00\x00\x00abc"),
		[]byte("RIFF\x08\x00\x00\x00WEBPVP8 \x00\x00\x00\x00"),
		[]byte("RIFF\x0c\x00\x00\x00WEBPVP8 \x09\x00\x00\x00"),
		[]byte("RIFF\x40\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00"),
		[]byte("RIFF\x40\x00\x00\x00WEBPVP8X\x09\x00\x00\x00"),
		[]byte("RIFF\x03\x00\x00\x00WEBP"),
		[]byte("RIFF\x40\x00\x00\x00WAVEfmt "),
		[]byte("RIFF\x40\x00\x00\x00WE"),
		[]byte("RIFF\x40\x00\x00"),
		[]byte("RIFF\x40\x00\x00\x00WEBPVP8 \x08\x00\x00\x80"),
	)
	if b, err := os.ReadFile(filepath.Join(root, "testdata/htmldoc/img/quad.webp")); err == nil {
		prefixes(b, 64)
	}
	if b, err := os.ReadFile(filepath.Join(root, "testdata/htmldoc/img/quad.heic")); err == nil {
		add(b)
	}
	add([]byte("not an image"), nil, []byte("\x89PNG"))
	return in
}

func gzipInputs() [][]byte {
	var in [][]byte
	gz := func(data []byte, h gzip.Header) []byte {
		var b bytes.Buffer
		w := gzip.NewWriter(&b)
		w.Header = h
		_, _ = w.Write(data)
		_ = w.Close()
		return b.Bytes()
	}
	body := []byte(strings.Repeat("hello gzip ", 50))
	plain := gz(body, gzip.Header{})
	named := gz(body, gzip.Header{Name: "name.svg", Comment: "a comment", Extra: []byte{1, 2, 3, 4}})
	in = append(in, plain, named, append(bytes.Clone(plain), plain...), append(bytes.Clone(plain), 0x1f), append(bytes.Clone(plain), "garbage!!!!"...))
	for n := 0; n <= 40; n++ {
		in = append(in, named[:n])
	}
	for _, n := range []int{len(plain) - 1, len(plain) - 4, len(plain) - 8, len(plain) - 9, len(plain) / 2} {
		in = append(in, plain[:n])
	}
	for _, i := range []int{2, len(plain) - 1, len(plain) - 5, 12, 20} {
		b := bytes.Clone(plain)
		b[i] ^= 0x55
		in = append(in, b)
	}
	// FLG.FHCRC: right and wrong; a name with no NUL in 512 bytes.
	hdr := []byte{0x1f, 0x8b, 8, 2, 0, 0, 0, 0, 0, 255}
	crc := crc32.ChecksumIEEE(hdr)
	deflated := plain[10:]
	in = append(in,
		append(append(bytes.Clone(hdr), byte(crc), byte(crc>>8)), deflated...),
		append(append(bytes.Clone(hdr), byte(crc+1), byte(crc>>8)), deflated...),
		append(append([]byte{0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 255}, bytes.Repeat([]byte{'a'}, 600)...), 0),
		append([]byte{0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 255}, bytes.Repeat([]byte{'a'}, 100)...),
		[]byte{0x1f, 0x8b, 7, 0, 0, 0, 0, 0, 0, 255},
		[]byte{0x1f, 0x8b},
	)
	return in
}

func TestRecordImageConfig(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the image headers")
	}
	var out strings.Builder
	for _, b := range imageConfigInputs(t, filepath.Join("..", "..")) {
		cfg, kind, err := image.DecodeConfig(bytes.NewReader(b))
		res := fmt.Sprintf("%s %dx%d", kind, cfg.Width, cfg.Height)
		if err != nil {
			res = "error: " + err.Error()
		}
		fmt.Fprintf(&out, "I\t%s\t%s\n", hex.EncodeToString(b), res)
	}
	for _, b := range gzipInputs() {
		var res string
		zr, err := gzip.NewReader(bytes.NewReader(b))
		if err != nil {
			res = "header: " + err.Error()
		} else {
			data, err := io.ReadAll(io.LimitReader(zr, 1<<20))
			if err != nil {
				res = "read: " + err.Error()
			} else {
				res = fmt.Sprintf("ok %d %08x", len(data), crc32.ChecksumIEEE(data))
			}
		}
		fmt.Fprintf(&out, "G\t%s\t%s\n", hex.EncodeToString(b), res)
	}
	if err := os.WriteFile(filepath.Join(dir, "image-config.txt"), []byte(out.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("image-config.txt: %d lines", strings.Count(out.String(), "\n"))
}
