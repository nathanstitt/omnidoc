//! Port scaffolding and the declaration probe.
//!
//! [`GoDump`] writes a value in the form that the Go recorder
//! (`pkg/internal/html/portcss_test.go`) writes by reflection, so that the
//! differential test can compare the two as text. It is deleted at cut-over.
//!
//! [`Perturb`] changes each field of a style in the way Go `perturb` does
//! (see `cascade.rs`, `decl_survives_substitution`).

use std::collections::BTreeMap;
use std::fmt::Write;

use omnidoc_render::Rgba8;

use crate::text::Text;

#[doc(hidden)]
pub trait GoDump {
    fn go_dump(&self, out: &mut String);

    fn go_dump_string(&self) -> String {
        let mut out = String::new();
        self.go_dump(&mut out);
        out
    }
}

fn dump_str(s: &str, out: &mut String) {
    out.push('"');
    for &c in s.as_bytes() {
        if !(0x20..0x7F).contains(&c) || c == b'"' || c == b'\\' {
            let _ = write!(out, "\\x{c:02x}");
        } else {
            out.push(char::from(c));
        }
    }
    out.push('"');
}

impl GoDump for str {
    fn go_dump(&self, out: &mut String) {
        dump_str(self, out);
    }
}

impl GoDump for String {
    fn go_dump(&self, out: &mut String) {
        dump_str(self, out);
    }
}

impl GoDump for Text {
    fn go_dump(&self, out: &mut String) {
        dump_str(self, out);
    }
}

impl GoDump for bool {
    fn go_dump(&self, out: &mut String) {
        out.push(if *self { 't' } else { 'f' });
    }
}

impl GoDump for i64 {
    fn go_dump(&self, out: &mut String) {
        let _ = write!(out, "{self}");
    }
}

impl GoDump for u8 {
    fn go_dump(&self, out: &mut String) {
        let _ = write!(out, "{self}");
    }
}

impl GoDump for f64 {
    fn go_dump(&self, out: &mut String) {
        let _ = write!(out, "f{:016x}", self.to_bits());
    }
}

impl GoDump for Rgba8 {
    fn go_dump(&self, out: &mut String) {
        let _ = write!(
            out,
            "{{R:{};G:{};B:{};A:{};}}",
            self.r, self.g, self.b, self.a
        );
    }
}

impl<T: GoDump> GoDump for [T] {
    fn go_dump(&self, out: &mut String) {
        let _ = write!(out, "[{}:", self.len());
        for v in self {
            v.go_dump(out);
            out.push(',');
        }
        out.push(']');
    }
}

impl<T: GoDump> GoDump for Vec<T> {
    fn go_dump(&self, out: &mut String) {
        self.as_slice().go_dump(out);
    }
}

impl<T: GoDump> GoDump for Option<Box<T>> {
    fn go_dump(&self, out: &mut String) {
        match self {
            None => out.push_str("nil"),
            Some(v) => {
                out.push('&');
                v.go_dump(out);
            }
        }
    }
}

impl<T: GoDump> GoDump for BTreeMap<String, T> {
    fn go_dump(&self, out: &mut String) {
        let _ = write!(out, "map[{}:", self.len());
        for (k, v) in self {
            dump_str(k, out);
            out.push('=');
            v.go_dump(out);
            out.push(',');
        }
        out.push(']');
    }
}

/// Changes a value as Go `perturb` does: text gets a suffix, a flag is
/// inverted, an integer and a colour channel get bits flipped, a float gets
/// an offset. A list, a pointer, a map and a type with private fields stay.
///
/// Go also flips the bits of an integer that is an enumeration, which gives
/// a value that no declaration can set. A Rust enum has no such value, so
/// the probe is made two times, with `alt` false and true, and an enum gets
/// two different variants. See `cascade::decl_survives_substitution`.
pub(crate) trait Perturb {
    fn perturb(&mut self, alt: bool);
}

impl Perturb for Text {
    fn perturb(&mut self, _: bool) {
        *self = Text::from(format!("{}\0probe", self.as_str()));
    }
}

impl Perturb for String {
    fn perturb(&mut self, _: bool) {
        self.push_str("\0probe");
    }
}

impl Perturb for bool {
    fn perturb(&mut self, _: bool) {
        *self = !*self;
    }
}

impl Perturb for i64 {
    fn perturb(&mut self, _: bool) {
        *self ^= 0x5F5F;
    }
}

impl Perturb for f64 {
    fn perturb(&mut self, _: bool) {
        *self += 1234.5;
    }
}

impl Perturb for Rgba8 {
    fn perturb(&mut self, _: bool) {
        (self.r, self.g, self.b, self.a) =
            (self.r ^ 0x5F, self.g ^ 0x5F, self.b ^ 0x5F, self.a ^ 0x5F);
    }
}

impl<T> Perturb for Vec<T> {
    fn perturb(&mut self, _: bool) {}
}

impl<T> Perturb for Option<Box<T>> {
    fn perturb(&mut self, _: bool) {}
}

impl<T> Perturb for BTreeMap<String, T> {
    fn perturb(&mut self, _: bool) {}
}

/// Defines a struct whose fields have the names of the Go struct, and
/// implements [`GoDump`] and [`Perturb`] for it.
macro_rules! go_struct {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $( $(#[$fmeta:meta])* $fvis:vis $field:ident : $ty:ty = $go:literal ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis struct $name {
            $( $(#[$fmeta])* $fvis $field: $ty ),*
        }

        impl $crate::port::GoDump for $name {
            fn go_dump(&self, out: &mut String) {
                out.push('{');
                $(
                    out.push_str($go);
                    out.push(':');
                    $crate::port::GoDump::go_dump(&self.$field, out);
                    out.push(';');
                )*
                out.push('}');
            }
        }

        impl $crate::port::Perturb for $name {
            #[allow(unused_variables)]
            fn perturb(&mut self, alt: bool) {
                $( $crate::port::Perturb::perturb(&mut self.$field, alt); )*
            }
        }
    };
}

/// Defines an enum whose variants have the values of the Go constants, in
/// order from 0, and implements [`GoDump`] and [`Perturb`] for it. The first
/// two variants are the two probe values.
macro_rules! go_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $(#[$m1:meta])* $first:ident,
            $(#[$m2:meta])* $second:ident
            $(, $(#[$mr:meta])* $rest:ident)* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
        $vis enum $name {
            $(#[$m1])*
            #[default]
            $first,
            $(#[$m2])*
            $second,
            $($(#[$mr])* $rest),*
        }

        impl $crate::port::GoDump for $name {
            fn go_dump(&self, out: &mut String) {
                $crate::port::GoDump::go_dump(&(*self as i64), out);
            }
        }

        impl $crate::port::Perturb for $name {
            fn perturb(&mut self, alt: bool) {
                *self = if alt { $name::$second } else { $name::$first };
            }
        }
    };
}

pub(crate) use {go_enum, go_struct};
