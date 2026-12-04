package omnidoc

// Differential cases for the Rust zip reader (rust/crates/zip): Go
// archive/zip NewReader, the file list, and File.Open read to the end with a
// limit, on the OOXML samples, built archives (stored, deflated, data
// descriptors, ZIP64, a prefix, comments, directories, unknown methods) and
// damaged variants. Each input gets a text transcript.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordZip

import (
	"archive/zip"
	"bufio"
	"bytes"
	"encoding/binary"
	"fmt"
	"hash/crc32"
	"hash/fnv"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func zipReadResult(f *zip.File, limit int64) string {
	rc, err := f.Open()
	if err != nil {
		return zipErrText(err)
	}
	defer func() { _ = rc.Close() }()
	b, err := io.ReadAll(io.LimitReader(rc, limit))
	if err != nil {
		return zipErrText(err)
	}
	h := fnv.New64a()
	_, _ = h.Write(b)
	return fmt.Sprintf("%d bytes %016x", len(b), h.Sum64())
}

// zipErrText is the error text; the offset of a flate error is not ported.
func zipErrText(err error) string {
	s := err.Error()
	if strings.HasPrefix(s, "flate: corrupt input") {
		return "flate: corrupt input"
	}
	return s
}

func zipTranscript(data []byte) string {
	var b strings.Builder
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		fmt.Fprintf(&b, "open: %v\n", zipErrText(err))
		return b.String()
	}
	fmt.Fprintf(&b, "comment %q, %d files\n", zr.Comment, len(zr.File))
	for _, f := range zr.File {
		fmt.Fprintf(&b, "file %q method=%d flags=%#x crc=%08x sizes=%d/%d\n", f.Name, f.Method, f.Flags, f.CRC32, f.CompressedSize64, f.UncompressedSize64)
		for _, limit := range []int64{1 << 26, 64, 1} {
			fmt.Fprintf(&b, "  read %d: %s\n", limit, zipReadResult(f, limit))
		}
	}
	return b.String()
}

// rawEntry is one entry of a hand-written archive.
type rawEntry struct {
	name       string
	method     uint16
	flags      uint16
	data       []byte // the stored bytes (compressed if method is 8)
	crc        uint32
	usize      uint64
	descriptor []byte // written after the data
	zip64      bool   // sizes and offset in a ZIP64 extra field
}

// rawZip writes the entries with a central directory, and a ZIP64 end
// record when zip64End is set.
func rawZip(entries []rawEntry, comment string, zip64End bool) []byte {
	var out bytes.Buffer
	le := binary.LittleEndian
	offsets := make([]int, len(entries))
	for i, e := range entries {
		offsets[i] = out.Len()
		h := make([]byte, 30)
		le.PutUint32(h, 0x04034b50)
		le.PutUint16(h[4:], 20)
		le.PutUint16(h[6:], e.flags)
		le.PutUint16(h[8:], e.method)
		le.PutUint32(h[14:], e.crc)
		le.PutUint32(h[18:], uint32(len(e.data)))
		le.PutUint32(h[22:], uint32(e.usize))
		le.PutUint16(h[26:], uint16(len(e.name)))
		out.Write(h)
		out.WriteString(e.name)
		out.Write(e.data)
		out.Write(e.descriptor)
	}
	dirStart := out.Len()
	for i, e := range entries {
		h := make([]byte, 46)
		le.PutUint32(h, 0x02014b50)
		le.PutUint16(h[4:], 20)
		le.PutUint16(h[6:], 20)
		le.PutUint16(h[8:], e.flags)
		le.PutUint16(h[10:], e.method)
		le.PutUint32(h[16:], e.crc)
		var extra []byte
		if e.zip64 {
			le.PutUint32(h[20:], 0xFFFFFFFF)
			le.PutUint32(h[24:], 0xFFFFFFFF)
			le.PutUint32(h[42:], 0xFFFFFFFF)
			extra = make([]byte, 4+24)
			le.PutUint16(extra, 1)
			le.PutUint16(extra[2:], 24)
			le.PutUint64(extra[4:], e.usize)
			le.PutUint64(extra[12:], uint64(len(e.data)))
			le.PutUint64(extra[20:], uint64(offsets[i]))
		} else {
			le.PutUint32(h[20:], uint32(len(e.data)))
			le.PutUint32(h[24:], uint32(e.usize))
			le.PutUint32(h[42:], uint32(offsets[i]))
		}
		le.PutUint16(h[28:], uint16(len(e.name)))
		le.PutUint16(h[30:], uint16(len(extra)))
		out.Write(h)
		out.WriteString(e.name)
		out.Write(extra)
	}
	dirSize := out.Len() - dirStart
	if zip64End {
		end64 := out.Len()
		h := make([]byte, 56)
		le.PutUint32(h, 0x06064b50)
		le.PutUint64(h[4:], 44)
		le.PutUint64(h[24:], uint64(len(entries)))
		le.PutUint64(h[32:], uint64(len(entries)))
		le.PutUint64(h[40:], uint64(dirSize))
		le.PutUint64(h[48:], uint64(dirStart))
		out.Write(h)
		loc := make([]byte, 20)
		le.PutUint32(loc, 0x07064b50)
		le.PutUint64(loc[8:], uint64(end64))
		le.PutUint32(loc[16:], 1)
		out.Write(loc)
	}
	end := make([]byte, 22)
	le.PutUint32(end, 0x06054b50)
	n, size, off := uint32(len(entries)), uint32(dirSize), uint32(dirStart)
	if zip64End {
		n, size, off = 0xFFFF, 0xFFFFFFFF, 0xFFFFFFFF
	}
	le.PutUint16(end[8:], uint16(n))
	le.PutUint16(end[10:], uint16(n))
	le.PutUint32(end[12:], size)
	le.PutUint32(end[16:], off)
	le.PutUint16(end[20:], uint16(len(comment)))
	out.Write(end)
	out.WriteString(comment)
	return out.Bytes()
}

func deflateBytes(t *testing.T, data []byte) []byte {
	var buf bytes.Buffer
	w := zip.NewWriter(&buf)
	f, err := w.CreateHeader(&zip.FileHeader{Name: "x", Method: zip.Deflate})
	if err != nil {
		t.Fatal(err)
	}
	_, _ = f.Write(data)
	_ = w.Close()
	zr, _ := zip.NewReader(bytes.NewReader(buf.Bytes()), int64(buf.Len()))
	raw, _ := zr.File[0].OpenRaw()
	b, _ := io.ReadAll(raw)
	return b
}

func TestRecordZip(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the zip reads")
	}
	type input struct {
		name string
		data []byte
	}
	var inputs []input
	add := func(name string, data []byte) { inputs = append(inputs, input{name, data}) }
	root := filepath.Join("..", "..")
	var samples []string
	for _, pat := range []string{"testdata/external/*/*.docx", "testdata/external/*/*.xlsx", "testdata/xlsx/*.xlsx"} {
		m, _ := filepath.Glob(filepath.Join(root, pat))
		samples = append(samples, m...)
	}
	for _, p := range samples {
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		rel, _ := filepath.Rel(root, p)
		add(rel, data)
	}

	text := []byte(strings.Repeat("The quick brown fox jumps over the lazy dog. ", 200))
	small := []byte("mimetypeapplication/epub+zip")
	// Archives from the Go writer: deflate and store with data descriptors.
	{
		var buf bytes.Buffer
		w := zip.NewWriter(&buf)
		_ = w.SetComment("a comment")
		f, _ := w.CreateHeader(&zip.FileHeader{Name: "mimetype", Method: zip.Store})
		_, _ = f.Write([]byte("application/epub+zip"))
		f, _ = w.Create("word/document.xml")
		_, _ = f.Write(text)
		_, _ = w.Create("dir/")
		f, _ = w.Create("empty.txt")
		_, _ = f.Write(nil)
		f, _ = w.Create("ünïcödé.xml")
		_, _ = f.Write(small)
		_ = w.Close()
		add("built/writer", buf.Bytes())
		add("built/prefix", append([]byte(strings.Repeat("#!prefix\n", 30)), buf.Bytes()...))
		var shifted bytes.Buffer
		shifted.WriteString(strings.Repeat("SFX", 100))
		w2 := zip.NewWriter(&shifted)
		w2.SetOffset(300)
		f, _ = w2.Create("a.xml")
		_, _ = f.Write(text)
		_ = w2.Close()
		add("built/prefix-counted", shifted.Bytes())
	}
	deflated := deflateBytes(t, text)
	crc := crc32.ChecksumIEEE(text)
	scrc := crc32.ChecksumIEEE(small)
	desc := func(sig bool, c uint32, csize, usize int) []byte {
		b := make([]byte, 0, 16)
		if sig {
			b = binary.LittleEndian.AppendUint32(b, 0x08074b50)
		}
		b = binary.LittleEndian.AppendUint32(b, c)
		b = binary.LittleEndian.AppendUint32(b, uint32(csize))
		return binary.LittleEndian.AppendUint32(b, uint32(usize))
	}
	add("raw/stored", rawZip([]rawEntry{{name: "a", data: small, crc: scrc, usize: uint64(len(small))}}, "", false))
	add("raw/stored-crc0", rawZip([]rawEntry{{name: "a", data: small, usize: uint64(len(small))}}, "", false))
	add("raw/stored-bad-crc", rawZip([]rawEntry{{name: "a", data: small, crc: 1, usize: uint64(len(small))}}, "", false))
	add("raw/stored-short", rawZip([]rawEntry{{name: "a", data: small, crc: scrc, usize: uint64(len(small) + 5)}}, "", false))
	add("raw/stored-long", rawZip([]rawEntry{{name: "a", data: small, crc: scrc, usize: 10}}, "", false))
	add("raw/deflated", rawZip([]rawEntry{{name: "a", method: 8, data: deflated, crc: crc, usize: uint64(len(text))}}, "", false))
	add("raw/deflated-short-size", rawZip([]rawEntry{{name: "a", method: 8, data: deflated, crc: crc, usize: 100}}, "", false))
	add("raw/deflated-long-size", rawZip([]rawEntry{{name: "a", method: 8, data: deflated, crc: crc, usize: uint64(len(text) + 1)}}, "", false))
	add("raw/deflated-cut", rawZip([]rawEntry{{name: "a", method: 8, data: deflated[:len(deflated)/2], crc: crc, usize: uint64(len(text))}}, "", false))
	add("raw/deflated-garbage", rawZip([]rawEntry{{name: "a", method: 8, data: []byte{0xff, 0xff, 0xff, 0xff, 0xff}, crc: crc, usize: 9000}}, "", false))
	add("raw/descriptor-sig", rawZip([]rawEntry{{name: "a", flags: 8, data: small, crc: scrc, usize: uint64(len(small)), descriptor: desc(true, scrc, len(small), len(small))}}, "", false))
	add("raw/descriptor-nosig", rawZip([]rawEntry{{name: "a", flags: 8, data: small, crc: scrc, usize: uint64(len(small)), descriptor: desc(false, scrc, len(small), len(small))}}, "", false))
	add("raw/descriptor-bad", rawZip([]rawEntry{{name: "a", flags: 8, data: small, crc: scrc, usize: uint64(len(small)), descriptor: desc(true, 7, len(small), len(small))}}, "", false))
	add("raw/descriptor-crc-both-wrong", rawZip([]rawEntry{{name: "a", flags: 8, data: small, crc: 9, usize: uint64(len(small)), descriptor: desc(true, 9, len(small), len(small))}}, "", false))
	add("raw/descriptor-missing", rawZip([]rawEntry{{name: "a", flags: 8, data: small, crc: scrc, usize: uint64(len(small))}}, "", false)[:30+1+len(small)])
	add("raw/method-99", rawZip([]rawEntry{{name: "a", method: 99, data: small, usize: uint64(len(small))}}, "", false))
	add("raw/method-1", rawZip([]rawEntry{{name: "a", method: 1, data: small, usize: uint64(len(small))}}, "", false))
	z64 := rawZip([]rawEntry{{name: "a", data: small, crc: scrc, usize: uint64(len(small))}}, "", true)
	// 65537 records in the ZIP64 end record and one entry: Go compares 16 bits.
	binary.LittleEndian.PutUint64(z64[len(z64)-22-20-56+32:], 65537)
	add("raw/zip64-count-16-bits", z64)
	// The entry lives in the comment of the end record, so its data
	// descriptor would be past the end of the file.
	{
		le := binary.LittleEndian
		local := make([]byte, 30)
		le.PutUint32(local, 0x04034b50)
		le.PutUint16(local[6:], 8)
		le.PutUint32(local[14:], scrc)
		le.PutUint16(local[26:], 1)
		local = append(append(local, 'a'), small...)
		cd := make([]byte, 46)
		le.PutUint32(cd, 0x02014b50)
		le.PutUint16(cd[8:], 8)
		le.PutUint32(cd[16:], scrc)
		le.PutUint32(cd[20:], uint32(len(small)))
		le.PutUint32(cd[24:], uint32(len(small)))
		le.PutUint16(cd[28:], 1)
		le.PutUint32(cd[42:], uint32(46+1+22))
		cd = append(cd, 'a')
		end := make([]byte, 22)
		le.PutUint32(end, 0x06054b50)
		le.PutUint16(end[8:], 1)
		le.PutUint16(end[10:], 1)
		le.PutUint32(end[12:], uint32(len(cd)))
		le.PutUint16(end[20:], uint16(len(local)))
		whole := append(append(cd, end...), local...)
		add("raw/descriptor-past-end", whole)
		add("raw/descriptor-past-end-4", append(append([]byte{}, whole...), 0x50, 0x4b, 0x07, 0x08))
	}
	add("raw/dir-with-size", rawZip([]rawEntry{{name: "d/", data: nil, usize: 4}}, "", false))
	add("raw/zip64", rawZip([]rawEntry{{name: "a", method: 8, data: deflated, crc: crc, usize: uint64(len(text)), zip64: true}, {name: "b", data: small, crc: scrc, usize: uint64(len(small)), zip64: true}}, "z", true))
	add("raw/zip64-entries-only", rawZip([]rawEntry{{name: "a", data: small, crc: scrc, usize: uint64(len(small)), zip64: true}}, "", false))
	add("raw/comment", rawZip([]rawEntry{{name: "a", data: small, crc: scrc, usize: uint64(len(small))}}, strings.Repeat("c", 300), false))
	z := rawZip([]rawEntry{{name: "a", data: small, crc: scrc, usize: uint64(len(small))}}, "abc", false)
	add("raw/comment-cut", z[:len(z)-2])
	// The end record far from the end: past the first 1024-byte block.
	add("raw/trailing-junk", append(append([]byte{}, z...), bytes.Repeat([]byte{0}, 3000)...))
	add("raw/trailing-junk-far", append(append([]byte{}, z...), bytes.Repeat([]byte{0}, 70000)...))
	add("raw/empty", rawZip(nil, "", false))
	add("raw/nothing", nil)
	add("raw/signature-only", []byte("PK\x05\x06"))
	twoA := rawZip([]rawEntry{{name: "a", data: small, crc: scrc, usize: uint64(len(small))}, {name: "b", data: small, crc: scrc, usize: uint64(len(small))}}, "", false)
	l := len(twoA)
	countWrong := append([]byte{}, twoA...)
	binary.LittleEndian.PutUint16(countWrong[l-22+10:], 3)
	add("raw/count-wrong", countWrong)
	count16 := append([]byte{}, twoA...)
	binary.LittleEndian.PutUint16(count16[l-22+10:], 2)
	binary.LittleEndian.PutUint16(count16[l-22+8:], 9)
	add("raw/count-this-disk", count16)
	offBad := append([]byte{}, twoA...)
	binary.LittleEndian.PutUint32(offBad[l-22+16:], uint32(l))
	add("raw/offset-past-end", offBad)
	hdrBad := append([]byte{}, twoA...)
	binary.LittleEndian.PutUint32(hdrBad[l-22-2*47:], 0x12345678) // the first central header
	add("raw/bad-central-signature", hdrBad)
	localBad := append([]byte{}, twoA...)
	localBad[0] = 'X'
	add("raw/bad-local-signature", localBad)

	seed := uint32(17)
	next := func(n int) int {
		seed = seed*1664525 + 1013904223
		return int(seed>>8) % n
	}
	base := len(inputs)
	for i, in := range inputs[:base] {
		if len(in.data) < 64 || (strings.HasPrefix(in.name, "testdata/") && i%3 != 0) {
			continue
		}
		for v := 0; v < 12; v++ {
			d := append([]byte(nil), in.data...)
			switch v % 3 {
			case 0:
				d = d[:1+next(len(d)-1)]
			case 1: // the central directory and the end record
				from := len(d) * 3 / 4
				for k := 0; k < 1+v/4; k++ {
					d[from+next(len(d)-from)] ^= uint8(1 + next(255))
				}
			default:
				for k := 0; k < 1+v/4; k++ {
					d[next(len(d))] ^= uint8(1 + next(255))
				}
			}
			add(fmt.Sprintf("%s#damaged%d", in.name, v), d)
		}
	}

	f, err := os.Create(filepath.Join(dir, "zip-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	put(uint32(len(inputs)))
	opened := 0
	for _, in := range inputs {
		bytesOut([]byte(in.name))
		bytesOut(in.data)
		tr := zipTranscript(in.data)
		if !strings.HasPrefix(tr, "open:") {
			opened++
		}
		bytesOut([]byte(tr))
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("zip-cases.bin: %d inputs, %d opened", len(inputs), opened)
}
