# html5lib tree-construction corpus

Snapshot of the `tree-construction` tests from
[html5lib-tests](https://github.com/html5lib/html5lib-tests), taken at commit
`9329e64694e7835d0dcff9811e22856ef6ad16f9` (2026-06-20).

Upstream removed this directory in commit
`224991ec10db04f056a89eed8b0bd8695fd2950e` ("Tree construction tests have moved
to WPT"). The snapshot is vendored so the parser adapter can be validated
offline and deterministically.

These files are MIT-licensed; see [`LICENSE`](LICENSE). They are only used by
`crates/nav-html/tests/tree_construction.rs`.

The 57 top-level `.dat` files are vendored. The upstream `scripted/` directory
is not included: those tests expect the DOM mutations performed by inline
scripts, which Nav does not execute.

`#document-fragment` cases are skipped because `nav-html` currently exposes
document parsing only. `#script-on` and `#script-off` cases are parsed with the
matching scripting flag; unmarked cases run in both modes.
