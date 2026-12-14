use kartta_lang::Extraction;

use super::extracted;

const COUNTED: &str = r"
export function none(): void {}
export function two(a: number, b: string): void {}
export function optional(a: number, b?: string, c = 1): void {}
export function rest(a: number, ...more: number[]): void {}
export function bound(this: Window, a: number): void {}
export function trailing(a: number, b: void, c: number | void): void {}
export const arrow = (a, b) => a;
export const single = a => a;
export const typed: (a: number, b?: number) => number = (a) => a;
export const wrapped = memo((a, b) => a);
export function over(a: string): void;
export function over(a: string, b: string, c: string): void;
export function over(a: string, b?: string): void {}
export function wide(a: string): void;
export function wide(a: string, b: string): void;
export function wide(...all: string[]): void {}
export class Box {
    size(): number { return 1; }
    get area(): number { return 1; }
    scale = (by: number) => by;
    typedScale: (by: number) => number = (by) => by;
}
export interface Shape {
    grow(by: number): void;
    shrink: (by: number, at?: number) => void;
}
export const shaped: Shape = { grow(by) {}, shrink: (by) => {} };
export const plain = { make(a, b) {}, build: (a) => a, memoized: memo((a) => a) };
";

const CALLS: &str = r"
function run(xs: number[], box: Box) {
    two(1, '');
    two(...xs);
    two(1, /* and */ '');
    tag`x`;
    new Box(1);
    box.size();
    xs.push(1, 2);
}
";

/// The fewest and the most arguments each definition of `name` takes, in the order the file declares them.
fn counts(extraction: &Extraction, name: &str) -> Vec<(u8, u8)> {
    (extraction.symbols.iter())
        .filter(|symbol| symbol.name == name)
        .map(|symbol| (symbol.fewest_arguments, symbol.most_arguments))
        .collect()
}

/// What each call of `callee` passes, in the order the file makes them.
fn passed(extraction: &Extraction, callee: &str) -> Vec<u8> {
    (extraction.calls.iter())
        .filter(|call| call.callee == callee)
        .map(|call| call.arguments)
        .collect()
}

#[test]
fn a_typescript_function_takes_one_past_its_parameters_and_a_method_its_parameters() {
    let extraction = extracted("src/counted.ts", COUNTED);

    assert_eq!(counts(&extraction, "none"), [(1, 1)]);
    assert_eq!(counts(&extraction, "two"), [(3, 3)]);
    assert_eq!(counts(&extraction, "arrow"), [(3, 3)]);
    assert_eq!(counts(&extraction, "single"), [(2, 2)]);
    assert_eq!(counts(&extraction, "make"), [(3, 3)]);
    assert_eq!(counts(&extraction, "build"), [(2, 2)]);
    assert_eq!(counts(&extraction, "size"), [(0, 0)]);
    assert_eq!(counts(&extraction, "scale"), [(1, 1)]);
    assert_eq!(counts(&extraction, "grow"), [(1, 1), (0, u8::MAX)]);
    assert_eq!(counts(&extraction, "shrink"), [(1, 2), (0, u8::MAX)]);
}

#[test]
fn a_typescript_parameter_a_call_may_leave_out_widens_what_its_function_takes() {
    let extraction = extracted("src/counted.ts", COUNTED);

    assert_eq!(counts(&extraction, "optional"), [(2, 4)]);
    assert_eq!(counts(&extraction, "rest"), [(2, u8::MAX)]);
    assert_eq!(counts(&extraction, "bound"), [(2, 2)]);
    assert_eq!(counts(&extraction, "trailing"), [(2, 4)]);
    assert_eq!(counts(&extraction, "over"), [(2, 2), (4, 4), (2, 4)]);
    assert_eq!(counts(&extraction, "wide"), [(2, 2), (3, 3), (2, 3)]);
}

#[test]
fn a_typescript_definition_whose_call_its_own_parameters_do_not_check_takes_any_number() {
    let extraction = extracted("src/counted.ts", COUNTED);

    assert_eq!(counts(&extraction, "typed"), [(0, u8::MAX)]);
    assert_eq!(counts(&extraction, "typedScale"), [(0, u8::MAX)]);
    assert_eq!(counts(&extraction, "wrapped"), [(0, u8::MAX)]);
    assert_eq!(counts(&extraction, "memoized"), [(0, u8::MAX)]);
    assert_eq!(counts(&extraction, "area"), [(0, u8::MAX)]);
}

#[test]
fn a_typescript_call_passes_one_past_what_it_writes_unless_a_spread_or_a_template_hides_it() {
    let extraction = extracted("src/calls.ts", CALLS);

    assert_eq!(passed(&extraction, "two"), [3, 0, 3]);
    assert_eq!(passed(&extraction, "tag"), [0]);
    assert_eq!(passed(&extraction, "Box"), [0]);
    assert_eq!(passed(&extraction, "size"), [1]);
    assert_eq!(passed(&extraction, "push"), [3]);
}

#[test]
fn a_typescript_call_of_more_arguments_than_a_count_holds_counts_the_most_one_holds() {
    let source = format!("two({});\n", ["0"; 300].join(", "));
    let extraction = extracted("src/many.ts", &source);

    assert_eq!(passed(&extraction, "two"), [u8::MAX - 1]);
}

#[test]
fn a_javascript_call_and_definition_count_nothing() {
    let definitions = extracted("src/counted.js", "export function two(a, b) {}\n");
    let calls = extracted("src/calls.js", "two(1, 2);\n");

    assert_eq!(counts(&definitions, "two"), [(0, u8::MAX)]);
    assert_eq!(passed(&calls, "two"), [0]);
}
