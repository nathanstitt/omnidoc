//! profile_tier_level (H.265 §7.3.3). Port of Go `ptl.go`.

use crate::bits::BitReader;
use crate::Error;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ProfileTierLevel {
    pub profile_space: u8,
    pub profile_idc: u8,
    /// general_profile_compatibility_flag[i] is bit 31 - i.
    pub compat: u32,
    pub level_idc: u8,
}

pub(crate) fn parse_ptl(r: &mut BitReader<'_>, max_sub_layers_minus1: usize) -> ProfileTierLevel {
    let profile_space = r.u(2) as u8;
    r.flag(); // general_tier_flag
    let mut p = ProfileTierLevel {
        profile_space,
        profile_idc: r.u(5) as u8,
        compat: r.u(32),
        ..Default::default()
    };
    r.u(4);
    r.u(32);
    r.u(11);
    r.u(1);
    p.level_idc = r.u(8) as u8;
    let mut present = Vec::with_capacity(max_sub_layers_minus1);
    for _ in 0..max_sub_layers_minus1 {
        present.push((r.flag(), r.flag()));
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            r.u(2);
        }
    }
    for (profile, level) in present {
        if profile {
            r.u(32);
            r.u(32);
            r.u(24);
        }
        if level {
            r.u(8);
        }
    }
    p
}

impl ProfileTierLevel {
    /// Main, Main 10, Main Still Picture, range extensions, and a profile
    /// that is compatible with one of these.
    pub fn check(&self) -> Result<(), Error> {
        if self.profile_space != 0 {
            return Err(Error::UnsupportedValue {
                feature: "profile space",
                value: i64::from(self.profile_space),
            });
        }
        if self.profile_idc > 5 && self.compat >> 26 & 0x1f == 0 {
            return Err(Error::UnsupportedValue {
                feature: "profile",
                value: i64::from(self.profile_idc),
            });
        }
        Ok(())
    }
}
