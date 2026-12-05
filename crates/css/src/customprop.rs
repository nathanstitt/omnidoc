//! Custom properties (CSS Variables 1). Port of Go `customprop.go`.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::port::{GoDump, Perturb};

/// The custom properties of an element, by their full name with the `--`.
/// They are inherited, their values are text that is not parsed until it is
/// substituted, and their names are case-sensitive. An element shares the
/// map of its parent until it declares a property.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CustomProps {
    map: Option<Arc<BTreeMap<String, String>>>,
}

impl CustomProps {
    pub fn len(&self) -> usize {
        self.map.as_ref().map_or(0, |m| m.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The declared text of a property. A property that is declared as empty
    /// text is `Some("")`; one that is not declared is `None`, and `var()`
    /// then uses its fallback.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.map.as_ref()?.get(name).map(String::as_str)
    }

    pub(crate) fn set(&mut self, name: &str, value: &str) {
        Arc::make_mut(self.map.get_or_insert_with(Default::default))
            .insert(name.to_string(), value.to_string());
    }
}

impl GoDump for CustomProps {
    fn go_dump(&self, out: &mut String) {
        out.push_str("{m:");
        match &self.map {
            Some(m) => m.go_dump(out),
            None => out.push_str("map[0:]"),
        }
        out.push_str(";}");
    }
}

/// Go does not change the map (its field is private).
impl Perturb for CustomProps {
    fn perturb(&mut self, _: bool) {}
}

/// Reports whether a declaration name is a custom property. `--` alone is
/// one.
pub fn is_custom_property(prop: &str) -> bool {
    prop.starts_with("--")
}
