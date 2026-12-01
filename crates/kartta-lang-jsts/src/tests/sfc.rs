use kartta_lang::{Extraction, FILE_SCOPE, SymbolKind};

use super::{attributed, extracted, includes, names, resolved};

fn lines(extraction: &Extraction) -> Vec<(&str, u32, u32)> {
    (extraction.symbols.iter())
        .map(|symbol| (symbol.name.as_str(), symbol.line, symbol.end_line))
        .collect()
}

#[test]
fn a_script_setup_block_yields_its_definitions_and_calls_at_their_lines_in_the_file() {
    let extraction = extracted(
        "src/Counter.vue",
        "<template>\n  <button @click=\"bump\">{{ count }}</button>\n</template>\n\n<script setup>\nimport { ref } \
         from 'vue'\n\nconst count = ref(0)\n\nfunction bump() {\n  count.value = step(count.value)\n}\n</script>\n",
    );

    assert_eq!(lines(&extraction), [("count", 8, 8), ("bump", 10, 12)]);
    assert_eq!(attributed(&extraction), [("", "ref"), ("bump", "step")]);
}

#[test]
fn both_blocks_parse_as_one_program_in_the_grammar_their_lang_names() {
    let extraction = extracted(
        "src/Panel.vue",
        "<script lang=\"ts\">\nexport interface PanelProps { title: string }\nexport function panelTitle(p: \
         PanelProps): string { return p.title }\n</script>\n\n<template><div /></template>\n\n<script setup \
         lang=\"ts\">\nconst props = defineProps<PanelProps>()\nconst title = panelTitle(props)\n</script>\n",
    );

    assert_eq!(
        lines(&extraction),
        [
            ("PanelProps", 2, 2),
            ("title", 2, 2),
            ("panelTitle", 3, 3),
            ("props", 9, 9),
            ("title", 10, 10)
        ]
    );
    let interface = &extraction.symbols[0];
    assert_eq!(
        (interface.kind, interface.exported),
        (SymbolKind::Interface, true)
    );
    assert_eq!(
        attributed(&extraction),
        [("", "defineProps"), ("", "panelTitle")]
    );
}

type Lined<'e> = Vec<(&'e str, u32)>;

fn file_scope(extraction: &Extraction) -> (Lined<'_>, Lined<'_>) {
    let calls = (extraction.calls.iter())
        .filter(|call| call.site_of == FILE_SCOPE)
        .map(|call| (call.callee.as_str(), call.line))
        .collect();
    let uses = (extraction.uses.iter())
        .filter(|site| site.site_of == FILE_SCOPE)
        .map(|site| (site.name.as_str(), site.line))
        .collect();
    (calls, uses)
}

#[test]
fn the_template_of_a_script_setup_uses_the_names_of_the_script_at_file_scope() {
    let extraction = extracted(
        "src/List.vue",
        concat!(
            "<script setup lang=\"ts\">\n",
            "import Row from './Row.vue'\n",
            "import { label } from './text'\n",
            "const rows = load()\n",
            "function pick(row: number) {}\n",
            "const active = 1\n",
            "const total = 2\n",
            "const hidden = 3\n",
            "</script>\n",
            "\n",
            "<template>\n",
            "  <!-- {{ active() }} -->\n",
            "  <ul :class=\"{ on: active, hidden: rows }\">\n",
            "    <Row v-for=\"(row, at) in rows\" :key=\"at\" @click=\"pick(at)\">\n",
            "      {{ label(row.pick) + 'pick' + `${total} hidden` }}\n",
            "    </Row>\n",
            "    <li v-for=\"label in [1]\" />\n",
            "    <list-item #default=\"{ pick }\" />\n",
            "    <list-item v-slot=\"{ hidden }\" />\n",
            "  </ul>\n",
            "</template>\n",
        ),
    );

    assert_eq!(
        file_scope(&extraction),
        (
            vec![("load", 4), ("Row", 14), ("pick", 14), ("label", 15)],
            vec![("active", 13), ("rows", 13), ("total", 15)]
        )
    );
}

#[test]
fn a_template_beside_a_plain_script_uses_nothing() {
    let extraction = extracted(
        "Plain.vue",
        "<template><p @click=\"go()\">{{ go }}</p></template>\n<script>\nexport function go() {}\n</script>\n",
    );

    assert_eq!(file_scope(&extraction), (vec![], vec![]));
}

#[test]
fn a_kebab_case_tag_calls_the_component_its_camel_or_pascal_name_binds() {
    let extraction = extracted(
        "Page.vue",
        "<script setup>\nimport ListItem from './ListItem.vue'\nconst myButton = {}\nconst button = 2\n</script>\n\
         <template>\n  \
         <list-item /><my-button /><div /><button />\n</template>\n",
    );

    assert_eq!(
        file_scope(&extraction),
        (vec![("ListItem", 7), ("myButton", 7)], vec![])
    );
}

#[test]
fn a_block_whose_lang_differs_from_the_first_block_s_yields_nothing() {
    let extraction = extracted(
        "Mixed.vue",
        "<script lang=\"ts\">\nexport function typed(): number { return 1 }\n</script>\n<script setup>\n\
         function plain() {}\n</script>\n",
    );

    assert_eq!(names(&extraction), ["typed"]);
}

#[test]
fn a_tsx_block_parses_its_jsx_and_an_unknown_lang_yields_nothing() {
    let tsx = extracted(
        "Box.vue",
        "<script setup lang=\"tsx\">\nconst Box = () => <Frame size={2} />\n</script>\n",
    );
    let coffee = extracted(
        "Box.vue",
        "<script lang=\"coffee\">\nsquare = (x) -> x * x\n</script>\n",
    );

    assert_eq!(attributed(&tsx), [("Box", "Frame")]);
    assert_eq!(names(&coffee), [""; 0]);
}

#[test]
fn only_root_blocks_count_and_the_first_of_each_kind_with_code_wins() {
    let extraction = extracted(
        "Nested.vue",
        "<!-- <script>function commented() {}</script> -->\n<template>\n  <template v-if=\"on\"><b /></template>\n  \
         <script>function nested() {}</script>\n</template>\n<script>\n</script>\n<script>\nfunction first() {}\n\
         </script>\n<script>\nfunction second() {}\n</script>\n",
    );

    assert_eq!(names(&extraction), ["first"]);
}

#[test]
fn a_block_that_names_a_src_yields_nothing() {
    let src_only = extracted("A.vue", "<script src=\"./a.js\"></script>\n");
    let setup_src = extracted(
        "B.vue",
        "<script>\nfunction kept() {}\n</script>\n<script setup src=\"./b.js\"></script>\n",
    );
    let script_src = extracted(
        "C.vue",
        "<script src=\"./c.js\">\nfunction dropped() {}\n</script>\n<script setup>\nfunction kept() {}\n</script>\n",
    );

    assert_eq!(names(&src_only), [""; 0]);
    assert_eq!(names(&setup_src), ["kept"]);
    assert_eq!(names(&script_src), ["kept"]);
}

#[test]
fn a_banner_in_the_script_marks_it_generated_and_a_long_template_line_does_not() {
    let banner = extracted(
        "G.vue",
        "<script>\n// @generated\nfunction made() {}\n</script>\n",
    );
    let long_line = format!(
        "<template><p>{}</p></template>\n<script>\nfunction written() {{}}\n</script>\n",
        "x".repeat(600)
    );
    let written = extracted("H.vue", &long_line);

    assert!(banner.symbols[0].flags.is_generated());
    assert!(!written.symbols[0].flags.is_generated());
}

#[test]
fn an_import_in_a_block_includes_the_file_it_names() {
    let files =
        kartta_lang::MemoryRepository::of_paths(["src/App.vue", "src/util.ts", "src/Child.vue"]);
    let extraction = resolved(
        "src/App.vue",
        "<script setup>\nimport Child from './Child.vue'\nimport { helper } from './util'\n</script>\n",
        &files,
    );

    assert_eq!(includes(&extraction), ["src/Child.vue", "src/util.ts"]);
}
