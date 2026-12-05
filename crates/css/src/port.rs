//! The declaration probe.
//!
//! [`Perturb`] changes each field of a style in the way Go `perturb` does
//! (see `cascade.rs`, `decl_survives_substitution`).

use std::collections::BTreeMap;

use omnidoc_render::Rgba8;

use crate::text::Text;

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

/// Defines a struct and implements [`Perturb`] for it. Each field carries
/// the name of its Go field (`= "Name"`), which documents the port and is
/// otherwise ignored.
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

        impl $crate::port::Perturb for $name {
            fn perturb(&mut self, alt: bool) {
                // A struct with no fields does not read `alt`.
                let _ = alt;
                $( $crate::port::Perturb::perturb(&mut self.$field, alt); )*
            }
        }
    };
}

/// Defines an enum whose variants have the values of the Go constants, in
/// order from 0, and implements [`Perturb`] for it. The first two variants
/// are the two probe values.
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

        impl $crate::port::Perturb for $name {
            fn perturb(&mut self, alt: bool) {
                *self = if alt { $name::$second } else { $name::$first };
            }
        }
    };
}

pub(crate) use {go_enum, go_struct};
