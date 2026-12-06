# Web Platform Tests: CSS reftests

A selection of the CSS reftests of the [Web Platform Tests](https://github.com/web-platform-tests/wpt)
(3-Clause BSD, see `LICENSE.md`), from commit `5b1610119463e24e1bd85746b390785d829a30ef`
(2026-12-05). The files keep their WPT paths, so that `/`-relative references resolve.

`crates/omnidoc/tests/wpt.rs` renders each test and its reference page and compares the rasters.

Selection, to keep the folder near 3 MB:

- Reftests with one `match` reference, no script and no `reftest-wait`, whose files are all in
  the WPT tree; no test, with its reference and files, above 10 KB; not `css/CSS2/csswg-issues`
  and not the experimental `grid-lanes`.
- All such tests of `css-break`, `css-page`, `css-position` and `css-tables`; an even sample of
  `css-backgrounds` (100), `css-flexbox` (150), `css-grid` (150) and each folder of `CSS2`
  (about 450 in all).
- `fonts/Ahem.ttf`, the test font.

Files:

- `tests.txt`: each line is a test and its reference.
- `expected-fail.txt`: the tests that fail now, with the reason. `OMNIDOC_UPDATE_WPT=1` writes it.
