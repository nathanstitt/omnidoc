//! Slash-separated paths, such as the entry names of an archive and the
//! references between the parts of a package. Each function works on the
//! text only; none reads the file system, and `\` is not a separator.

/// The shortest path with the same meaning: repeated slashes, `.`
/// elements, and `..` elements with an element before them are removed,
/// and `..` at the start of a rooted path is dropped. A trailing slash is
/// removed (except for `/`), and an empty result is `.`.
pub fn clean_bytes(p: &[u8]) -> Vec<u8> {
    if p.is_empty() {
        return b".".to_vec();
    }
    let rooted = p[0] == b'/';
    let mut out: Vec<u8> = Vec::with_capacity(p.len());
    if rooted {
        out.push(b'/');
    }
    // The length of the part of `out` that `..` cannot remove.
    let dotdot_floor = out.len();
    let mut dotdot = dotdot_floor;
    let mut r = usize::from(rooted);
    let n = p.len();
    while r < n {
        if p[r] == b'/' || (p[r] == b'.' && (r + 1 == n || p[r + 1] == b'/')) {
            r += 1;
        } else if p[r] == b'.' && p[r + 1] == b'.' && (r + 2 == n || p[r + 2] == b'/') {
            r += 2;
            if out.len() > dotdot {
                let mut w = out.len() - 1;
                while w > dotdot && out[w] != b'/' {
                    w -= 1;
                }
                out.truncate(w);
            } else if !rooted {
                if !out.is_empty() {
                    out.push(b'/');
                }
                out.extend_from_slice(b"..");
                dotdot = out.len();
            }
        } else {
            if (rooted && out.len() != 1) || (!rooted && !out.is_empty()) {
                out.push(b'/');
            }
            while r < n && p[r] != b'/' {
                out.push(p[r]);
                r += 1;
            }
        }
    }
    if out.is_empty() {
        return b".".to_vec();
    }
    out
}

/// [`clean_bytes`] of a string.
pub fn clean(p: &str) -> String {
    // Whole elements are kept or removed, so the result is UTF-8.
    String::from_utf8_lossy(&clean_bytes(p.as_bytes())).into_owned()
}

/// The elements that are not empty, joined with `/` and cleaned; "" when
/// all are empty.
pub fn join(elems: &[&str]) -> String {
    let parts: Vec<&str> = elems.iter().copied().filter(|e| !e.is_empty()).collect();
    if parts.is_empty() {
        return String::new();
    }
    clean(&parts.join("/"))
}

/// All but the last element, cleaned (`.` when there is one element).
pub fn dir(p: &str) -> String {
    clean(p.rfind('/').map_or("", |i| &p[..=i]))
}

/// The suffix from the last dot of the last element, with the dot (`.png`;
/// all of `.bashrc`), or "".
pub fn ext(p: &str) -> &str {
    let last = p.rfind('/').map_or(0, |i| i + 1);
    p[last..].rfind('.').map_or("", |i| &p[last + i..])
}

/// The last element, with no trailing slashes; "." for "" and "/" for a
/// path of slashes.
pub fn base(p: &str) -> &str {
    if p.is_empty() {
        return ".";
    }
    let p = p.trim_end_matches('/');
    if p.is_empty() {
        return "/";
    }
    p.rfind('/').map_or(p, |i| &p[i + 1..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_element() {
        for (p, want) in [
            ("", "."),
            ("/", "/"),
            ("//", "/"),
            ("a/b", "b"),
            ("a/b/", "b"),
            ("x", "x"),
            ("/a", "a"),
        ] {
            assert_eq!(base(p), want, "{p:?}");
        }
    }

    #[test]
    fn clean_join_dir_ext() {
        for (p, want) in [
            ("", "."),
            ("a/../..", ".."),
            ("/../a//b/./c/", "/a/b/c"),
            ("a/b/../../../c", "../c"),
            ("./", "."),
        ] {
            assert_eq!(clean(p), want, "{p}");
        }
        assert_eq!(join(&["", ""]), "");
        assert_eq!(join(&["OEBPS", "../img/a.png"]), "img/a.png");
        assert_eq!(dir("a/b/c.xhtml"), "a/b");
        assert_eq!(dir("c.xhtml"), ".");
        assert_eq!(dir("/c"), "/");
        assert_eq!(ext("a.b/c"), "");
        assert_eq!(ext("a/c.tar.GZ"), ".GZ");
        assert_eq!(ext("."), ".");
    }
}
