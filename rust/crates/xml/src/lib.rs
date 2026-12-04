//! The XML layer that the OOXML and EPUB readers share: a tokenizer with
//! the tokens of Go `encoding/xml`, an element tree ([`dom`]), and the
//! rules of Go `xml.Unmarshal` that change a result ([`unmarshal`]).

pub mod dom;
pub mod unmarshal;
