//! The graph tools over the script of a Vue single-file component, their answers pinned in full.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and an integration test crate is built \
              without cfg(test), so the client's helpers fail the test by a failed expectation"
)]

#[expect(
    dead_code,
    reason = "the helpers serve every test crate, and this one calls some of them"
)]
mod common;

use serde_json::json;

use common::{Client, tree, unsearched_names};

const COMP_VUE: &str = concat!(
    "<script lang=\"ts\">\n",
    "export function vueTwice(x: number): number { return x * 2 }\n",
    "</script>\n\n<template><div /></template>\n",
);
const USE_TS: &str = concat!(
    "import { vueTwice } from './Comp.vue'\n\n",
    "export function tsUser(x: number): number { return vueTwice(x) }\n",
);

#[test]
fn a_function_of_a_component_script_is_found_at_its_line_and_a_typescript_call_of_it_binds() {
    let tree = tree(&[("Comp.vue", COMP_VUE), ("use.ts", USE_TS)]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer("find_symbols", &json!({"query": "vueTwice"})),
        [
            r#"<symbols of="vueTwice" total="1">"#,
            concat!(
                r#"<hit name="vueTwice" kind="function" lang="jsts" loc="Comp.vue:2" "#,
                r#"sig="function vueTwice(x: number): number"/>"#,
            ),
            "</symbols>",
        ]
        .join("\n")
    );
    assert_eq!(
        client.answer("find_callees", &json!({"name": "tsUser"})),
        [
            r#"<callees of="tsUser" total="1">"#,
            r#"<match lang="jsts" of="tsUser" loc="use.ts:3" total="1" unexpanded="1">"#,
            r#"<ref name="vueTwice" loc="Comp.vue:2" role="consumer" hops="1" at="3"/>"#,
            "</match>",
            "</callees>",
        ]
        .join("\n")
    );
}

const COUNTER_VUE: &str = concat!(
    "<script setup>\n",
    "import { ref } from 'vue'\n\n",
    "const count = ref(0)\n\n",
    "function bump() {\n  count.value++\n}\n\n",
    "function unusedHelper() {}\n",
    "</script>\n\n",
    "<template>\n  <button @click=\"bump\">{{ count }}</button>\n</template>\n",
);

#[test]
fn a_function_the_template_alone_uses_is_used_at_file_scope_and_not_listed_unused() {
    let tree = tree(&[("Counter.vue", COUNTER_VUE)]);
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    assert_eq!(
        client.answer("find_unused", &json!({})),
        [
            r#"<unused total="1" live="1">"#,
            r#"<unjudged unobservable="1"/>"#,
            r#"<symbol name="unusedHelper" kind="function" lang="jsts" loc="Counter.vue:10"/>"#,
            &unsearched_names(1),
            "</unused>",
        ]
        .join("\n")
    );
    assert_eq!(
        client.answer("find_references", &json!({"name": "bump"})),
        [
            r#"<references of="bump" total="1">"#,
            r#"<match lang="jsts" of="bump" loc="Counter.vue:6-8" kind="function" total="0" file_scope="1">"#,
            r#"<file_scope path="Counter.vue" at="14"/>"#,
            "</match>",
            "</references>",
        ]
        .join("\n")
    );
}
