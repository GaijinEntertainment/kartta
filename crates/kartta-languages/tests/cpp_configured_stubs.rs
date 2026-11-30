//! What a C call reaches where a header defines a stub of a function under one branch of a conditional and a source
//! file that includes the header defines the function: the source file's definition is compiled only where the
//! conditional leaves the stub out, so a call that binds the stub binds that definition too, unless several source
//! files define it.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector};
use tempfile::TempDir;

const PCI_HEADER: &str = "#ifdef CONFIG_PCI
int pci_get(int id);
#else
static inline int pci_get(int id) { return 0; }
#endif
";

const PCI_SOURCE: &str = "#include \"../inc/pci.h\"
int pci_get(int id) { return id; }
";

const STATIC_SOURCE: &str = "#include \"../inc/pci.h\"
static int pci_get(int id) { return 1; }
";

const DECLARING_SOURCE: &str = "#include \"../inc/pci.h\"
int pci_get(int id);
";

const NAMESAKE: &str = "int pci_get(int id) { return -id; }
";

const NAMESPACED_SOURCE: &str = "#include \"../inc/pci.h\"
namespace other {
int pci_get(int id) { return id; }
}
";

const CLK_HEADER: &str = "#ifdef CONFIG_CLK
int clk_rate(int id);
#else
inline int clk_rate(int id) { return 0; }
#endif
";

const CLK_SOURCE: &str = "#include \"../inc/clk.h\"
int clk_rate(int id) { return id; }
";

const CLK_OVERLOAD: &str = "#include \"../inc/clk.h\"
int clk_rate(float id) { return 1; }
";

const POOL_HEADER: &str = "template <class T> int pool_get(T id) { return 0; }
";

const POOL_SOURCE: &str = "#include \"../inc/pool.h\"
int pool_get(int id) { return id; }
";

const NET_HEADER: &str = "int net_up(int id);
#include \"net_impl.h\"
";

const NET_INLINE: &str = "#ifndef NET_OWN
inline int net_up(int id) { return 0; }
#endif
";

const NET_SOURCE: &str = "#include \"../inc/net.h\"
int net_up(int id) { return id; }
";

const GFX_HEADER: &str = "namespace gfx {
#ifdef GFX_OWN
int draw(int n);
#else
inline int draw(int n) { return 0; }
#endif
}
";

const GFX_SOURCE: &str = "#include \"../inc/gfx.h\"
namespace gfx {
int draw(int n) { return n; }
}
";

const GFX_OUT_OF_LINE: &str = "#include \"../inc/gfx.h\"
int gfx::draw(int n) { return -n; }
";

const USER: &str = "#include \"../inc/clk.h\"
#include \"../inc/pool.h\"
#include \"../inc/net.h\"
#include \"../inc/gfx.h\"
int rate(void) { return clk_rate(3); }
int pooled(void) { return pool_get(3); }
int link(void) { return net_up(3); }
int paint(void) { return gfx::draw(3); }
";

const IRQ_HEADER: &str = "#ifndef CONFIG_IRQ_OWN
static inline int irq_get(void) { return 0; }
#endif
";

const IRQ_SOURCE: &str = "#include \"../../inc/irq.h\"
int irq_get(void) { return 1; }
";

const DMA_HEADER: &str = "#ifndef CONFIG_DMA
static inline int dma_get(void) { return 0; }
#endif
";

const DMA_UMBRELLA: &str = "#include \"dma.h\"
";

const DMA_SOURCE: &str = "#include \"../inc/all.h\"
int dma_get(void) { return 1; }
";

const CALLER: &str = "#include \"../inc/pci.h\"
#include \"../inc/irq.h\"
#include \"../inc/dma.h\"
int probe(void) { return pci_get(3); }
int reset(void) { return irq_get(); }
int fetch(void) { return dma_get(); }
";

fn build() -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    let files = [
        ("inc/pci.h", PCI_HEADER),
        ("inc/irq.h", IRQ_HEADER),
        ("src/pci.c", PCI_SOURCE),
        ("src/quiet.c", STATIC_SOURCE),
        ("src/decl.c", DECLARING_SOURCE),
        ("inc/dma.h", DMA_HEADER),
        ("inc/all.h", DMA_UMBRELLA),
        ("src/dma.c", DMA_SOURCE),
        ("src/drv.c", CALLER),
        ("tools/pci.c", NAMESAKE),
        ("tests/pci_test.c", PCI_SOURCE),
        ("src/other.cpp", NAMESPACED_SOURCE),
        ("inc/clk.h", CLK_HEADER),
        ("src/clk.cpp", CLK_SOURCE),
        ("src/clk_float.cpp", CLK_OVERLOAD),
        ("inc/pool.h", POOL_HEADER),
        ("src/pool.cpp", POOL_SOURCE),
        ("inc/net.h", NET_HEADER),
        ("inc/net_impl.h", NET_INLINE),
        ("src/net.cpp", NET_SOURCE),
        ("inc/gfx.h", GFX_HEADER),
        ("src/gfx.cpp", GFX_SOURCE),
        ("src/gfx_method.cpp", GFX_OUT_OF_LINE),
        ("src/use.cpp", USER),
        ("arch/a/irq.c", IRQ_SOURCE),
        ("arch/b/irq.c", IRQ_SOURCE),
    ];
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["cpp"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

fn callees(engine: &Engine, body: &str) -> Vec<(String, String, u32)> {
    let (_, graph) = engine.graph_of("src/drv.c").expect("C++ claims the file");
    let walk = graph
        .callees(body, Limits::new(1))
        .expect("the caller is defined");
    let mut callees: Vec<(String, String, u32)> = (walk.reached.iter())
        .map(|reached| {
            let callee = &reached.symbol;
            (
                callee.qualified_name.to_owned(),
                callee.file.to_owned(),
                callee.line,
            )
        })
        .collect();
    callees.sort_unstable();
    callees
}

#[test]
fn a_call_of_a_header_s_stub_binds_the_definition_of_a_source_file_that_includes_the_header() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "probe"),
        [
            ("pci_get".to_owned(), "inc/pci.h".to_owned(), 4),
            ("pci_get".to_owned(), "src/pci.c".to_owned(), 2),
        ]
    );
}

#[test]
fn a_call_of_a_header_s_stub_binds_the_definition_of_a_source_file_that_includes_the_header_through_another()
 {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "fetch"),
        [
            ("dma_get".to_owned(), "inc/dma.h".to_owned(), 2),
            ("dma_get".to_owned(), "src/dma.c".to_owned(), 2),
        ]
    );
}

#[test]
fn the_callers_of_a_source_file_s_definition_list_the_calls_of_the_header_s_stub() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("src/pci.c").expect("C++ claims the file");

    let walk = graph
        .callers(Selector::new("pci_get", Some("src/pci.c")), Limits::new(1))
        .expect("pci_get is defined");

    let callers: Vec<(&str, u32)> = (walk.reached.iter())
        .map(|reached| (reached.symbol.qualified_name, reached.line))
        .collect();
    assert_eq!(callers, [("probe", 4)]);
}

#[test]
fn a_namesake_in_a_file_that_reaches_no_header_of_the_stub_binds_no_call_of_it() {
    let (_tree, engine) = build();
    let (_, graph) = engine.graph_of("tools/pci.c").expect("C++ claims the file");

    let walk = graph
        .callers(
            Selector::new("pci_get", Some("tools/pci.c")),
            Limits::new(1),
        )
        .expect("pci_get is defined");

    let callers: Vec<&str> = (walk.reached.iter())
        .map(|reached| reached.symbol.qualified_name)
        .collect();
    assert_eq!(callers, Vec::<&str>::new());
}

#[test]
fn a_call_of_a_header_s_stub_that_two_source_files_define_binds_the_stub_alone() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "reset"),
        [("irq_get".to_owned(), "inc/irq.h".to_owned(), 2)]
    );
}

#[test]
fn a_call_of_an_inline_stub_binds_the_source_file_s_definition_of_its_parameters_alone() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "rate"),
        [
            ("clk_rate".to_owned(), "inc/clk.h".to_owned(), 4),
            ("clk_rate".to_owned(), "src/clk.cpp".to_owned(), 2),
        ]
    );
}

#[test]
fn a_call_of_a_template_binds_no_namesake_of_a_source_file_that_includes_it() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "pooled"),
        [("pool_get".to_owned(), "inc/pool.h".to_owned(), 1)]
    );
}

#[test]
fn a_call_of_a_declaration_that_links_no_definition_binds_none_past_a_conditional() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "link"),
        [("net_up".to_owned(), "inc/net.h".to_owned(), 1)]
    );
}

#[test]
fn a_definition_the_graph_reads_as_a_method_stands_for_no_function_past_a_conditional() {
    let (_tree, engine) = build();

    assert_eq!(
        callees(&engine, "paint"),
        [
            ("gfx::draw".to_owned(), "inc/gfx.h".to_owned(), 5),
            ("gfx::draw".to_owned(), "src/gfx.cpp".to_owned(), 3),
        ]
    );
}
