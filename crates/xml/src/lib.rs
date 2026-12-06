//! The XML layer that the OOXML and EPUB readers share: a tokenizer with
//! the tokens of Go `encoding/xml`, an element tree ([`dom`]), the rules
//! of Go `xml.Unmarshal` that change a result ([`unmarshal`]), and the
//! token stream of Go `xml.Decoder.Token` ([`decoder`], and with the
//! namespaces resolved, [`ns`]), the number text of the parts
//! ([`number`]), the case mapping of names ([`case`]), and the escape of
//! XML and HTML output ([`escape`]).

pub mod case;
pub mod decoder;
pub mod dom;
pub mod escape;
pub mod ns;
pub mod number;
pub mod unmarshal;
