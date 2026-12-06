//! The XML layer that the OOXML and EPUB readers share: a tokenizer and an
//! element tree ([`dom`]), the rules that map an element to a struct shape
//! ([`unmarshal`]), a checked token stream ([`decoder`], and with the
//! namespaces resolved, [`ns`]), the number text of the parts
//! ([`number`]), the case mapping of names ([`case`]), and the escape of
//! XML and HTML output ([`escape`]).

pub mod case;
mod case_fold_table;
pub mod decoder;
pub mod dom;
pub mod escape;
pub mod ns;
pub mod number;
pub mod unmarshal;
