use kartta_lang::path::{base, dir, has_component, join, shared_segments, sole};
use kartta_lang::{
    Callable, CallableRole, Extraction, ImportRef, IncludeRef, LibraryUse, RawExtraction,
    Repository, Resolver, Symbol, SymbolFlags, SymbolId, SymbolKind,
};

use crate::{EXTENSIONS, LIBRARY_USE, QUOTED_INCLUDE};

const HEADER_EXTENSIONS: [&str; 6] = ["", ".h", ".hpp", ".c", ".cpp", ".cc"];

/// The headers POSIX.1-2024 specifies, ISO C's among them, sorted.
const POSIX_HEADERS: [&str; 86] = [
    "aio.h",
    "arpa/inet.h",
    "assert.h",
    "complex.h",
    "cpio.h",
    "ctype.h",
    "devctl.h",
    "dirent.h",
    "dlfcn.h",
    "endian.h",
    "errno.h",
    "fcntl.h",
    "fenv.h",
    "float.h",
    "fmtmsg.h",
    "fnmatch.h",
    "ftw.h",
    "glob.h",
    "grp.h",
    "iconv.h",
    "inttypes.h",
    "iso646.h",
    "langinfo.h",
    "libgen.h",
    "libintl.h",
    "limits.h",
    "locale.h",
    "math.h",
    "monetary.h",
    "mqueue.h",
    "ndbm.h",
    "net/if.h",
    "netdb.h",
    "netinet/in.h",
    "netinet/tcp.h",
    "nl_types.h",
    "poll.h",
    "pthread.h",
    "pwd.h",
    "regex.h",
    "sched.h",
    "search.h",
    "semaphore.h",
    "setjmp.h",
    "signal.h",
    "spawn.h",
    "stdalign.h",
    "stdarg.h",
    "stdatomic.h",
    "stdbool.h",
    "stddef.h",
    "stdint.h",
    "stdio.h",
    "stdlib.h",
    "stdnoreturn.h",
    "string.h",
    "strings.h",
    "sys/ipc.h",
    "sys/mman.h",
    "sys/msg.h",
    "sys/resource.h",
    "sys/select.h",
    "sys/sem.h",
    "sys/shm.h",
    "sys/socket.h",
    "sys/stat.h",
    "sys/statvfs.h",
    "sys/time.h",
    "sys/times.h",
    "sys/types.h",
    "sys/uio.h",
    "sys/un.h",
    "sys/utsname.h",
    "sys/wait.h",
    "syslog.h",
    "tar.h",
    "termios.h",
    "tgmath.h",
    "threads.h",
    "time.h",
    "uchar.h",
    "unistd.h",
    "utmpx.h",
    "wchar.h",
    "wctype.h",
    "wordexp.h",
];

pub(crate) struct CppResolver;

impl Resolver for CppResolver {
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction {
        Includes::new(repository).resolve(raw, path)
    }
}

struct Includes<'r> {
    repository: &'r dyn Repository,
}

impl<'r> Includes<'r> {
    const fn new(repository: &'r dyn Repository) -> Self {
        Self { repository }
    }

    fn include(&self, spec: &str, quoted: bool, path: &str) -> Option<String> {
        if spec.starts_with("./") || spec.starts_with("../") {
            return self.probe(&join(dir(path), spec)?);
        }

        if quoted
            && let Some(local) = join(dir(path), spec)
            && self.repository.contains(&local)
        {
            return Some(local);
        }

        if self.repository.contains(spec) {
            return Some(spec.to_owned());
        }
        let mut candidates: Vec<String> = self.repository.files_named(base(spec)).collect();
        let mut suffixed = candidates
            .iter()
            .filter(|candidate| ends_at_segment(candidate, spec));
        match (suffixed.next(), suffixed.next()) {
            (Some(hit), None) => return Some(hit.clone()),
            (Some(_), Some(_)) => {
                return enclosing_copy(&candidates, spec, path)
                    .or_else(|| nearest_copy(&candidates, spec, quoted, path));
            }
            (None, _) => {}
        }
        if candidates.len() == 1 {
            return candidates.pop();
        }

        self.probe(spec)
    }

    // constraint: clang opens the file the build's file system finds, and one that ignores letter case, as Windows'
    // does, finds a file whose path differs from the specifier in case alone, which clang enters with only a warning
    // that the path is not portable; so an include that names no file in its own case names the one file that it
    // names in another: the file at its own path, from the including file's directory first if quoted or relative,
    // else the one that ends in it at a `/`, and none where two do; a file only of its last component's name is not
    // taken, since a specifier whose directories no file's path holds spells a library the tree does not hold, as
    // `<boost/tuple/tuple.hpp>` does
    fn in_another_case(&self, spec: &str, quoted: bool, path: &str) -> Option<String> {
        let candidates: Vec<String> = self
            .repository
            .files_named_ignoring_case(base(spec))
            .collect();
        let named = |target: &str| {
            sole(
                candidates
                    .iter()
                    .filter(|candidate| candidate.eq_ignore_ascii_case(target))
                    .cloned(),
            )
        };
        if (quoted || spec.starts_with("./") || spec.starts_with("../"))
            && let Some(local) = join(dir(path), spec)
            && let Some(hit) = named(&local)
        {
            return Some(hit);
        }

        named(spec).or_else(|| {
            sole(
                (candidates.iter())
                    .filter(|candidate| ends_at_segment_ignoring_case(candidate, spec))
                    .cloned(),
            )
        })
    }

    // constraint: a header POSIX specifies comes with the toolchain or the system, and a tree's copy of one is a
    // stand-in for a system that lacks it, a Windows `win32/netinet/tcp.h`, or a C library's own, which a build reads
    // only through an include directory it sets for that project, so an angle include of one names the copy whose root
    // holds the including file, the deepest where roots nest, else the copy whose root sits beside it in the deepest
    // directory, and none where two sit as deep; an angle include searches only the directories a build sets, never
    // the including file's, so a bare name's copy is read only where a build sets its directory for the files under it,
    // as crashpad's Windows build sets `compat/win`, and one beside the includer is not
    fn system_stand_in(&self, spec: &str, path: &str) -> Option<String> {
        let candidates: Vec<String> = self.repository.files_named(base(spec)).collect();
        let enclosing = enclosing_copy(&candidates, spec, path);
        if enclosing.is_some() || !spec.contains('/') {
            return enclosing;
        }
        sole_highest(
            copies(&candidates, spec)
                .filter(|(root, _)| sits_beside(root, path))
                .map(|(root, candidate)| (root.matches('/').count(), candidate)),
        )
    }

    fn probe(&self, stem: &str) -> Option<String> {
        HEADER_EXTENSIONS
            .iter()
            .map(|extension| format!("{stem}{extension}"))
            .find(|candidate| self.repository.contains(candidate))
    }
}

impl Includes<'_> {
    fn resolve(&self, raw: RawExtraction, path: &str) -> Extraction {
        let (mut extraction, directives) = raw.into_extraction(path);

        let is_test = is_test_file(path);
        let path_flags = SymbolFlags::empty()
            .with_test(is_test)
            .with_generated(name_marks_generated(base(path)));
        extraction.flag_symbols(path_flags);
        if is_c_source(path) {
            export_c_constants(&mut extraction);
            extraction.calls_name_no_type = true;
        }

        for directive in directives {
            if directive.form == LIBRARY_USE {
                let last_line = (directive.names.first())
                    .and_then(|last| last.parse().ok())
                    .unwrap_or(u32::MAX);
                (extraction.library_uses).push(LibraryUse::new(
                    directive.spec,
                    directive.line,
                    last_line,
                ));
                continue;
            }
            let quoted = directive.form == QUOTED_INCLUDE;
            let target = if !quoted && is_posix_header(&directive.spec) {
                self.system_stand_in(&directive.spec, path)
            } else {
                self.include(&directive.spec, quoted, path)
                    .or_else(|| self.in_another_case(&directive.spec, quoted, path))
            };
            match target {
                Some(target) => extraction.includes.push(IncludeRef::new(target)),
                None => extraction.imports.push(ImportRef::new(
                    directive.spec,
                    Vec::new(),
                    directive.line,
                )),
            }
        }
        if is_test {
            let includes = extraction.includes.iter();
            extraction.test_includes = includes
                .filter(|include| !is_test_file(&include.target))
                .map(|include| include.target.clone())
                .collect();
        }

        extraction
    }
}

fn is_posix_header(spec: &str) -> bool {
    POSIX_HEADERS.binary_search(&spec).is_ok()
}

fn is_c_source(path: &str) -> bool {
    base(path)
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("c"))
}

/// Exports each file-scope constant C links outside its file, keyed as the definition a header's `extern` declares.
fn export_c_constants(extraction: &mut Extraction) {
    for (index, symbol) in (0u32..).zip(&mut extraction.symbols) {
        if symbol.exported || !has_c_external_linkage(symbol) {
            continue;
        }
        symbol.exported = true;
        extraction.callables.push(Callable::new(
            SymbolId(index),
            symbol.qualified_name.clone(),
            CallableRole::Definition,
        ));
    }
}

// constraint: C gives a file-scope `const` external linkage where C++ gives it internal linkage, and the extraction
// reads every file as C++, so only the signature still shows a `static` that keeps a C constant to its file
fn has_c_external_linkage(symbol: &Symbol) -> bool {
    symbol.kind == SymbolKind::Constant
        && symbol.owner.is_none()
        && !symbol.signature.as_deref().is_some_and(|signature| {
            signature
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|word| word == "static")
        })
}

// constraint: several copies of a library each end in the specifier, and a file of one copy reaches its own through
// the include path its build sets, so the copy whose root holds the including file is meant, the deepest root if
// roots nest
fn enclosing_copy(candidates: &[String], spec: &str, path: &str) -> Option<String> {
    sole_highest(
        copies(candidates, spec)
            .filter(|(root, _)| path.starts_with(root))
            .map(|(root, candidate)| (root.len(), candidate)),
    )
}

// constraint: a file under no copy's root reaches the copy that the include path of its build sets, and a build sets
// the copy that sits beside the code it builds, so the copy whose directory shares the most leading directories with
// the including file's is meant, else the one copy beside it, and none where two are as near; a bare name in angle
// brackets names none, since it spells a system header, `<time.h>`, that some library of the repository vendors a copy
// of for another platform
fn nearest_copy(candidates: &[String], spec: &str, quoted: bool, path: &str) -> Option<String> {
    if !quoted && !spec.contains('/') {
        return None;
    }
    let from = dir(path);
    let shared = |candidate: &String| shared_segments(dir(candidate), from);
    let nearest = copies(candidates, spec)
        .map(|(_, candidate)| shared(candidate))
        .max()?;
    let tied =
        || copies(candidates, spec).filter(move |(_, candidate)| shared(candidate) == nearest);
    sole_highest(tied().map(|(_, candidate)| (0, candidate))).or_else(|| {
        sole_highest(
            tied()
                .filter(|(root, _)| sits_beside(root, path))
                .map(|(_, candidate)| (0, candidate)),
        )
    })
}

// constraint: a build sets the include directory of the project it builds, which sits in a directory that holds the
// project's sources, `include/` beside `drivers/`, so of the copies nearest the including file, the one whose root sits
// in a directory holding the including file is meant, and none where two do
fn sits_beside(root: &str, path: &str) -> bool {
    let parent = root
        .trim_end_matches('/')
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent);
    parent.is_empty()
        || path
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Each candidate that ends in `spec` at a segment, with its root: its path less the specifier.
fn copies<'c>(candidates: &'c [String], spec: &str) -> impl Iterator<Item = (&'c str, &'c String)> {
    candidates
        .iter()
        .filter(move |candidate| ends_at_segment(candidate, spec))
        .map(move |candidate| (&candidate[..candidate.len() - spec.len()], candidate))
}

/// The candidate ranked highest, or none where two share the highest rank.
fn sole_highest<'c>(ranked: impl Iterator<Item = (usize, &'c String)>) -> Option<String> {
    let mut highest: Option<(usize, &String)> = None;
    let mut tied = false;
    for (rank, candidate) in ranked {
        match highest {
            Some((held, _)) if rank < held => {}
            Some((held, _)) if rank == held => tied = true,
            _ => {
                highest = Some((rank, candidate));
                tied = false;
            }
        }
    }
    highest
        .filter(|_| !tied)
        .map(|(_, candidate)| candidate.clone())
}

fn ends_at_segment(path: &str, spec: &str) -> bool {
    path.strip_suffix(spec)
        .is_some_and(|head| head.ends_with('/'))
}

fn ends_at_segment_ignoring_case(path: &str, spec: &str) -> bool {
    (path.len().checked_sub(spec.len()))
        .and_then(|at| path.split_at_checked(at))
        .is_some_and(|(head, tail)| head.ends_with('/') && tail.eq_ignore_ascii_case(spec))
}

fn is_test_file(path: &str) -> bool {
    let name = base(path);
    let stem = name.rfind('.').map_or(name, |dot| &name[..dot]);
    if stem.ends_with("Test")
        || stem.ends_with("_test")
        || stem.ends_with("_unittest")
        || stem.starts_with("test_")
    {
        return true;
    }

    has_component(path, &["test", "tests", "unittest", "unittests"])
}

#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "`.pb` is the stem protobuf writes, always in lower case, not an extension a person spells"
)]
fn name_marks_generated(name: &str) -> bool {
    if name.ends_with("_generated.h")
        || name.contains(".gen.")
        || name.contains("_gen.")
        || name.contains("_AOT.")
    {
        return true;
    }

    name.rsplit_once('.')
        .filter(|(_, extension)| EXTENSIONS.contains(extension))
        .map_or(name, |(stem, _)| stem)
        .ends_with(".pb")
}

#[cfg(test)]
mod tests {
    use kartta_lang::{Language, MemoryRepository};

    use super::*;
    use crate::Cpp;

    fn resolved(source: &[u8], path: &str, files: &[&'static str]) -> Extraction {
        let cpp = Cpp::new();
        let repository = MemoryRepository::of_paths(files);
        cpp.resolver(&repository)
            .resolve(cpp.extract(source), path, &repository)
    }

    fn targets(extraction: &Extraction) -> Vec<&str> {
        extraction
            .includes
            .iter()
            .map(|include| include.target.as_str())
            .collect()
    }

    fn modules(extraction: &Extraction) -> Vec<&str> {
        extraction
            .imports
            .iter()
            .map(|import| import.module.as_str())
            .collect()
    }

    #[test]
    fn a_using_of_the_library_namespace_holds_to_the_end_of_its_scope_or_conditional_group() {
        let source = b"#include <vector>
using namespace std;
namespace app {
using std::vector;
}
void f()
{
  using namespace std;
}
#ifdef HAVE_SPAN
using std::span;
#else
#endif
using namespace std::chrono;
using other::thing;
";
        let extraction = resolved(source, "src/uses.cpp", &["src/uses.cpp"]);
        let uses: Vec<_> = (extraction.library_uses.iter())
            .map(|used| (used.spelling.as_str(), used.line, used.last_line))
            .collect();

        assert_eq!(
            uses,
            [
                ("std::", 2, 16),
                ("std::vector", 4, 5),
                ("std::", 8, 9),
                ("std::span", 11, 12)
            ]
        );
        assert_eq!(modules(&extraction), ["vector"], "a using is no include");
    }

    #[test]
    fn include_resolves_against_the_repository_and_a_miss_stays_an_import() {
        let extraction = resolved(
            b"#include \"core/util.h\"\n#include <vector>\nvoid anchor() {}\n",
            "src/widget.cpp",
            &["src/core/util.h", "src/widget.cpp"],
        );

        assert_eq!(extraction.file, "src/widget.cpp");
        assert_eq!(targets(&extraction), ["src/core/util.h"]);
        assert_eq!(modules(&extraction), ["vector"]);
        assert_eq!(extraction.imports[0].line, 2);
    }

    #[test]
    fn include_resolver_matches_segment_suffix_and_sole_candidate() {
        let extraction = resolved(
            b"#include \"core/widget.h\"\n#include \"other.h\"\n#include \"lib/util.h\"\nvoid anchor() {}\n",
            "src/main.cpp",
            &["src/xcore/widget.h", "src/core/widget.h", "third_party/other.h", "a/util.h", "b/util.h"],
        );

        assert_eq!(
            targets(&extraction),
            ["src/core/widget.h", "third_party/other.h"]
        );
        assert_eq!(modules(&extraction), ["lib/util.h"]);
    }

    #[test]
    fn quoted_include_prefers_the_including_files_directory() {
        let files = [
            "drv/dx11/driver.h",
            "drv/dx12/driver.h",
            "drv/vulkan/driver.h",
            "drv/vulkan/impl.cpp",
            "drv/common/impl.cpp",
        ];
        let source = b"#include \"driver.h\"\n#include <driver.h>\nvoid run() {}\n";

        let beside = resolved(source, "drv/vulkan/impl.cpp", &files);
        let apart = resolved(source, "drv/common/impl.cpp", &files);

        assert_eq!(
            targets(&beside),
            ["drv/vulkan/driver.h", "drv/vulkan/driver.h"]
        );
        assert_eq!(targets(&apart), Vec::<&str>::new());
        assert_eq!(modules(&apart), ["driver.h", "driver.h"]);
    }

    #[test]
    fn an_include_several_copies_end_in_names_the_copy_that_holds_the_includer_else_the_nearest() {
        let files = [
            "racing/main/app.h",
            "flight/main/app.h",
            "flight/render/scene.cpp",
            "libs/zlib/zlib.h",
            "libs/zlib/contrib/zlib.h",
            "vendor/zlib/zlib.h",
        ];
        let source = b"#include \"main/app.h\"\n#include <zlib.h>\nvoid run() {}\n";
        let quoted = b"#include \"zlib.h\"\nvoid run() {}\n";

        let inside = resolved(source, "flight/render/scene.cpp", &files);
        let nested = resolved(source, "libs/zlib/contrib/inflate.c", &files);
        let outside = resolved(source, "game/scene.cpp", &files);
        let beside_quoted = resolved(quoted, "vendor/png/png.c", &files);
        let beside_angled = resolved(source, "vendor/png/png.c", &files);
        let between_nested = resolved(quoted, "libs/png/png.c", &files);

        assert_eq!(targets(&inside), ["flight/main/app.h"]);
        assert_eq!(modules(&inside), ["zlib.h"]);
        assert_eq!(targets(&nested), ["libs/zlib/contrib/zlib.h"]);
        assert_eq!(modules(&nested), ["main/app.h"]);
        assert_eq!(targets(&outside), Vec::<&str>::new());
        assert_eq!(modules(&outside), ["main/app.h", "zlib.h"]);
        assert_eq!(targets(&beside_quoted), ["vendor/zlib/zlib.h"]);
        assert_eq!(
            modules(&beside_angled),
            ["main/app.h", "zlib.h"],
            "a bare name in angle brackets spells a system header"
        );
        assert_eq!(targets(&between_nested), ["libs/zlib/zlib.h"]);
    }

    #[test]
    fn an_include_outside_every_copy_names_the_copy_sharing_the_most_directories() {
        let files = [
            "engine/physx/include/foundation/PxAllocator.h",
            "thirdparty/physx/include/foundation/PxAllocator.h",
            "engine/phys/body.cpp",
        ];
        let source = b"#include \"foundation/PxAllocator.h\"\n#include <foundation/PxAllocator.h>\nvoid grow() {}\n";

        let extraction = resolved(source, "engine/phys/body.cpp", &files);

        assert_eq!(
            targets(&extraction),
            [
                "engine/physx/include/foundation/PxAllocator.h",
                "engine/physx/include/foundation/PxAllocator.h"
            ]
        );
        assert_eq!(modules(&extraction), Vec::<&str>::new());
    }

    #[test]
    fn copies_as_near_the_includer_name_the_one_whose_root_sits_beside_it() {
        let files = [
            "include/core/blk.h",
            "include/api/core/blk.h",
            "include/core/sg.h",
            "tools/sim/core/sg.h",
            "tools/one/api/core/blk.h",
            "tools/two/api/core/blk.h",
            "arch/one/include/asm/io.h",
            "arch/two/include/asm/io.h",
            "tools/include/asm/io.h",
            "inc1/kit/w.h",
            "inc2/kit/w.h",
            "lib/zinc/zlib/zlib.h",
            "lib/vendor/z/zlib/zlib.h",
        ];
        let source = b"#include <core/blk.h>\n#include \"core/sg.h\"\n#include <asm/io.h>\n\
                       #include <kit/w.h>\nvoid run() {}\n";
        let nested = b"#include <zlib/zlib.h>\nvoid run() {}\n";

        let driver = resolved(source, "drivers/disk/disk.c", &files);
        let library = resolved(nested, "lib/png/png.c", &files);
        let tool = resolved(source, "tools/test/test.c", &files);
        let sibling = resolved(source, "toolsets/test.c", &files);

        assert_eq!(
            targets(&driver),
            ["include/core/blk.h", "include/core/sg.h"]
        );
        assert_eq!(
            modules(&driver),
            ["asm/io.h", "kit/w.h"],
            "no root sits beside the includer, or two do"
        );
        assert_eq!(targets(&library), ["lib/zinc/zlib/zlib.h"]);
        assert_eq!(
            modules(&tool)[0],
            "core/blk.h",
            "the copy beside a farther directory is not meant"
        );
        assert_eq!(targets(&sibling), targets(&driver));
    }

    #[test]
    fn an_include_no_file_names_in_its_case_names_the_one_file_it_names_in_another() {
        let files = [
            "math/sse2neon/SSE2NEON.h",
            "math/lib/ml.h",
            "geom/nurbs/nurbsCurve.h",
            "app/core/Config.h",
            "app/Core/config.h",
            "app/src/Header.h",
            "app/src/main.cpp",
            "lib/util.h",
            "app/src/Util.h",
            "gui/Widget.h",
            "gui/WIDGET.h",
            "common/Math.hpp",
            "rapidcheck/gen/Tuple.hpp",
            "other/HEADER.h",
            "geom/xnurbs/NURBSCURVE.h",
            "Root.h",
            "deep/root.h",
        ];
        let source =
            b"#include \"sse2neon.h\"\n#include <nurbs/NurbsCurve.h>\n#include \"header.h\"\n\
                       #include \"util.h\"\n#include \"widget.h\"\n#include \"core/CONFIG.h\"\n\
                       #include <../../common/math.hpp>\n#include <boost/tuple/tuple.hpp>\n#include <ROOT.h>\n\
                       void run() {}\n";

        let extraction = resolved(source, "app/src/main.cpp", &files);
        let from_math = resolved(
            b"#include \"sse2neon.h\"\nvoid run() {}\n",
            "math/lib/ml.h",
            &files,
        );

        assert_eq!(targets(&from_math), ["math/sse2neon/SSE2NEON.h"]);
        assert_eq!(
            targets(&extraction),
            [
                "math/sse2neon/SSE2NEON.h",
                "geom/nurbs/nurbsCurve.h",
                "app/src/Header.h",
                "lib/util.h",
                "common/Math.hpp",
                "Root.h"
            ],
            "a file in the specifier's own case wins over one beside the includer in another"
        );
        assert_eq!(
            modules(&extraction),
            ["widget.h", "core/CONFIG.h", "boost/tuple/tuple.hpp"],
            "two files that differ only in case name none, and one of the name alone none"
        );
    }

    #[test]
    fn an_angle_include_of_a_posix_header_names_only_a_stand_in_beside_or_holding_the_includer() {
        let files = [
            "libs/queue/win32/netinet/tcp.h",
            "libs/queue/win32/unistd.h",
            "libs/queue/queue.c",
            "libs/curl/lib/socket.c",
            "libc/include/sys/types.h",
            "libc/src/misc/uname.c",
            "proj/net/netinet/tcp.h",
        ];
        let angled = b"#include <netinet/tcp.h>\n#include <unistd.h>\n#include <sys/types.h>\nvoid run() {}\n";
        let quoted = b"#include \"netinet/tcp.h\"\nvoid run() {}\n";
        let other_case = b"#include <UNISTD.H>\nvoid run() {}\n";

        let beside = resolved(angled, "libs/queue/queue.c", &files);
        let apart = resolved(angled, "libs/curl/lib/socket.c", &files);
        let libc = resolved(angled, "libc/src/misc/uname.c", &files);
        let in_another_case = resolved(other_case, "libs/curl/lib/socket.c", &files);
        let quoted_apart = resolved(quoted, "proj/net/conn.c", &files);

        assert_eq!(targets(&beside), ["libs/queue/win32/netinet/tcp.h"]);
        assert_eq!(
            modules(&beside),
            ["unistd.h", "sys/types.h"],
            "a bare name's root is a directory an angle include does not search"
        );
        assert_eq!(
            modules(&apart),
            ["netinet/tcp.h", "unistd.h", "sys/types.h"],
            "another project's build reads the system's header"
        );
        assert_eq!(targets(&libc), ["libc/include/sys/types.h"]);
        assert_eq!(
            targets(&in_another_case),
            ["libs/queue/win32/unistd.h"],
            "a specifier POSIX does not spell is no system header"
        );
        assert_eq!(targets(&quoted_apart), ["proj/net/netinet/tcp.h"]);
    }

    #[test]
    fn an_angle_posix_include_names_the_copy_holding_the_includer_before_one_beside_it() {
        let files = [
            "compat/android/sys/mman.h",
            "compat/linux/sys/mman.h",
            "compat/linux/sys/mman_memfd_create.cc",
        ];

        let extraction = resolved(
            b"#include <sys/mman.h>\nvoid run() {}\n",
            "compat/linux/sys/mman_memfd_create.cc",
            &files,
        );

        assert_eq!(targets(&extraction), ["compat/linux/sys/mman.h"]);
    }

    #[test]
    fn an_angle_posix_include_names_the_deepest_copy_beside_it_and_none_of_two_as_deep() {
        let source = b"#include <sys/mman.h>\nvoid run() {}\n";
        let nested = [
            "compat/android/sys/mman.h",
            "compat/linux/inc/sys/mman.h",
            "compat/linux/src/memfd.cc",
        ];
        let siblings = [
            "compat/android/sys/mman.h",
            "compat/linux/sys/mman.h",
            "compat/util.cc",
        ];

        let deeper = resolved(source, "compat/linux/src/memfd.cc", &nested);
        let tied = resolved(source, "compat/util.cc", &siblings);

        assert_eq!(targets(&deeper), ["compat/linux/inc/sys/mman.h"]);
        assert_eq!(modules(&tied), ["sys/mman.h"]);
    }

    #[test]
    fn an_angle_include_of_a_bare_posix_name_names_only_the_copy_whose_directory_holds_the_includer()
     {
        let files = [
            "compat/win/time.h",
            "compat/win/time.cc",
            "compat/win/strings/strings.cc",
            "compat/util.cc",
        ];
        let source = b"#include <time.h>\nvoid run() {}\n";

        let inside = resolved(source, "compat/win/time.cc", &files);
        let below = resolved(source, "compat/win/strings/strings.cc", &files);
        let beside = resolved(source, "compat/util.cc", &files);

        assert_eq!(targets(&inside), ["compat/win/time.h"]);
        assert_eq!(targets(&below), ["compat/win/time.h"]);
        assert_eq!(modules(&beside), ["time.h"]);
    }

    #[test]
    fn a_quoted_include_of_a_posix_header_takes_the_rules_of_every_other_header() {
        let files = ["proj/lib/net/netinet/tcp.h", "proj/app/main.c"];
        let source = b"#include \"netinet/tcp.h\"\n#include <netinet/tcp.h>\nvoid run() {}\n";

        let extraction = resolved(source, "proj/app/main.c", &files);

        assert_eq!(targets(&extraction), ["proj/lib/net/netinet/tcp.h"]);
        assert_eq!(modules(&extraction), ["netinet/tcp.h"]);
    }

    #[test]
    fn an_angle_include_of_a_posix_header_names_no_copy_at_the_top_of_the_tree() {
        let files = ["sys/types.h", "libs/curl/lib/socket.c"];

        let extraction = resolved(
            b"#include <sys/types.h>\nvoid run() {}\n",
            "libs/curl/lib/socket.c",
            &files,
        );

        assert_eq!(modules(&extraction), ["sys/types.h"]);
    }

    #[test]
    fn a_system_float_header_names_no_vendored_file_and_a_quoted_one_its_neighbour() {
        let files = [
            "src/a.cpp",
            "vendor/flac/include/private/float.h",
            "vendor/flac/include/private/lpc.c",
        ];

        let angled = resolved(b"#include <float.h>\nvoid run() {}\n", "src/a.cpp", &files);
        let quoted = resolved(
            b"#include \"float.h\"\nvoid run() {}\n",
            "vendor/flac/include/private/lpc.c",
            &files,
        );

        assert_eq!(modules(&angled), ["float.h"]);
        assert_eq!(targets(&quoted), ["vendor/flac/include/private/float.h"]);
    }

    #[test]
    fn the_posix_headers_are_sorted_for_their_binary_search() {
        assert!(POSIX_HEADERS.is_sorted());
    }

    #[test]
    fn exact_include_match_beats_earlier_suffix_match() {
        let extraction = resolved(
            b"#include \"widget/utils.h\"\nvoid run() {}\n",
            "widget/main.cpp",
            &["app/widget/utils.h", "widget/utils.h", "widget/main.cpp"],
        );

        assert_eq!(targets(&extraction), ["widget/utils.h"]);
    }

    #[test]
    fn a_relative_include_resolves_from_the_including_files_directory_and_probes_extensions() {
        let extraction = resolved(
            b"#include \"../common/math\"\n#include \"./local.h\"\n#include \"../../../outside.h\"\nvoid run() {}\n",
            "src/render/scene.cpp",
            &["src/common/math.hpp", "src/render/local.h", "outside.h"],
        );

        assert_eq!(
            targets(&extraction),
            ["src/common/math.hpp", "src/render/local.h"]
        );
        assert_eq!(modules(&extraction), ["../../../outside.h"]);
    }

    #[test]
    fn a_specifier_without_a_candidate_of_its_name_probes_header_extensions() {
        let extraction = resolved(
            b"#include <core/config>\nvoid run() {}\n",
            "app/main.cpp",
            &["core/config.h"],
        );

        assert_eq!(targets(&extraction), ["core/config.h"]);
    }

    #[test]
    fn macro_includes_emit_no_import() {
        let extraction = resolved(
            b"#include SOME_MACRO\n#include <vector>\nvoid anchor() {}\n",
            "src/inc.cpp",
            &[],
        );

        assert_eq!(targets(&extraction), Vec::<&str>::new());
        assert_eq!(modules(&extraction), ["vector"]);
    }

    #[test]
    fn test_files_mark_every_symbol_as_test() {
        let source = b"\nvoid helper() {}\n";

        for path in [
            "src/fooTest.cpp",
            "src/foo_test.cc",
            "src/foo_unittest.cpp",
            "src/test_foo.cpp",
            "app/test/a.cpp",
            "app/tests/b.cpp",
            "app/unittest/c.cpp",
            "prog/unittests/x.cpp",
            "phys/bullet/Tests/a.cpp",
            "phys/physx/UnitTests/b.h",
        ] {
            let extraction = resolved(source, path, &[]);
            assert!(
                extraction
                    .symbols
                    .iter()
                    .all(|symbol| symbol.flags.is_test()),
                "{path}"
            );
        }
        let production = resolved(source, "prog/engine/foo.cpp", &[]);
        assert!(!production.symbols[0].flags.is_test());
    }

    #[test]
    fn generated_file_names_flag_every_symbol_as_generated() {
        let source = b"\nvoid emitted() {}\n";

        for path in [
            "src/foo.pb.cc",
            "src/foo.pb.cpp",
            "src/foo.pb.h",
            "src/foo.pb.hpp",
            "src/foo.pb.cxx",
            "src/foo.pb.hxx",
            "src/foo.pb.hh",
            "src/foo.pb.inl",
            "src/foo.pb.inc",
            "src/schema_generated.h",
            "src/foo.gen.cpp",
            "src/foo_gen.cpp",
            "src/foo_AOT.cpp",
        ] {
            let extraction = resolved(source, path, &[]);
            assert!(extraction.symbols[0].flags.is_generated(), "{path}");
        }
        let hand_written = resolved(source, "src/foo.cpp", &[]);
        assert!(!hand_written.symbols[0].flags.is_generated());
    }

    #[test]
    fn a_file_scope_constant_of_a_c_file_is_exported_unless_static() {
        let source = b"const int limit = 4;\nstatic const int local_limit = 2;\nconst static int other = 1;\n\
                       void use_them(void) { const int inner = 3; }\n";

        let exported = |path: &str| -> Vec<(String, bool)> {
            resolved(source, path, &[])
                .symbols
                .iter()
                .filter(|symbol| symbol.kind == SymbolKind::Constant)
                .map(|symbol| (symbol.name.clone(), symbol.exported))
                .collect()
        };

        let in_c = exported("src/limits.c");
        assert_eq!(
            in_c,
            [
                ("limit".to_owned(), true),
                ("local_limit".to_owned(), false),
                ("other".to_owned(), false)
            ]
        );
        let keys: Vec<(String, CallableRole)> = resolved(source, "src/limits.c", &[])
            .callables
            .iter()
            .filter(|callable| !callable.key.contains('('))
            .map(|callable| (callable.key.clone(), callable.role))
            .collect();
        assert_eq!(
            keys,
            [("limit".to_owned(), CallableRole::Definition)],
            "the constant C links outside its file defines what a header's `extern` declares"
        );
        assert_eq!(exported("src/LIMITS.C"), in_c);
        let unexported = [
            ("limit".to_owned(), false),
            ("local_limit".to_owned(), false),
            ("other".to_owned(), false),
        ];
        assert_eq!(exported("src/limits.cpp"), unexported);
        assert_eq!(exported("src/limits.h"), unexported);
    }

    #[test]
    fn path_flags_add_to_what_the_bytes_showed() {
        let extraction = resolved(
            b"// @generated by tool\nint main() { return 0; }\n",
            "tools/tests/gen.cpp",
            &[],
        );

        let flags = extraction.symbols[0].flags;
        assert!(flags.is_generated());
        assert!(flags.is_entry());
        assert!(flags.is_test());
    }
}
