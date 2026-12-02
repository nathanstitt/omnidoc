package docx

import (
	"bytes"
	"encoding/xml"
	"errors"
	"fmt"
	"io"
)

// HeaderFooter is a parsed header or footer part (w:hdr / w:ftr): a sequence of
// block-level content (paragraphs, tables) rendered in the page margin band.
type HeaderFooter struct {
	Blocks []Block
	// Rels maps a relationship id to its target for THIS part (its own
	// _rels/headerN.xml.rels). OPC scopes relationship ids to their source part,
	// so a header's drawings and hyperlinks resolve here, not through
	// Document.Rels — the two sets routinely reuse the same ids (rId1, ...).
	// A parsed part always carries it (empty when the part has none). A
	// hand-built part may leave it nil: its ids then resolve through
	// Document.Rels (e.g. an id from AddImage), and Write copies the ones it
	// uses into the part's own relationships.
	Rels map[string]Relationship
}

// parseHdrFtr parses a header/footer part. root is the expected root local name
// ("hdr" or "ftr"); the body content uses the same block grammar as w:body.
func parseHdrFtr(data []byte, root string) (*HeaderFooter, error) {
	hf := &HeaderFooter{}
	dec := xml.NewDecoder(bytes.NewReader(data))
	for {
		tok, err := dec.Token()
		if err != nil {
			if errors.Is(err, io.EOF) {
				break
			}
			return nil, fmt.Errorf("%w: %s: %v", ErrMalformedXML, root, err)
		}
		se, ok := tok.(xml.StartElement)
		if !ok || se.Name.Space != wNS || se.Name.Local != root {
			continue
		}
		// Consume the root's children with the shared block-consumption loop.
		if err := fillBlocksUntil(dec, root, &hf.Blocks); err != nil {
			return nil, err
		}
		return hf, nil
	}
	return hf, nil
}
