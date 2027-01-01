// usage: node probe.mjs <typescript.js> <tree> < <questions>
// A question is a line [file, line, name]; its answer the line [[file, line, name], [definition, ...], reason], as
// harness/lib/judge.py reads it. A definition is [file, first line, line of its name].
import { existsSync, realpathSync } from "node:fs";
import path from "node:path";
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";

const [library, tree] = process.argv.slice(2);
const { default: ts } = await import(pathToFileURL(library));
const root = realpathSync.native(tree).replaceAll("\\", "/");

const questions = new Map();
for await (const line of createInterface({ input: process.stdin })) {
  const [file, at, name] = JSON.parse(line);
  const asked = questions.get(file) ?? new Map();
  questions.set(file, asked.set(at, [...(asked.get(at) ?? []), name]));
}

const configs = new Map();
function nearestConfig(directory) {
  if (!configs.has(directory)) {
    const own = ["tsconfig.json", "jsconfig.json"]
      .map((name) => path.posix.join(root, directory, name))
      .find((file) => existsSync(file));
    configs.set(directory, own ?? (directory === "." ? undefined : nearestConfig(path.posix.dirname(directory))));
  }
  return configs.get(directory);
}

function programOf(config, files) {
  const host = { ...ts.sys, onUnRecoverableConfigFileDiagnostic() {} };
  const parsed = config && ts.getParsedCommandLineOfConfigFile(config, {}, host);
  const options = {
    ...(parsed?.options ?? {
      target: ts.ScriptTarget.ESNext,
      module: ts.ModuleKind.ESNext,
      moduleResolution: ts.ModuleResolutionKind.Bundler,
    }),
    allowJs: true,
    noEmit: true,
    ignoreDeprecations: "6.0",
  };
  const asked = files.map((file) => path.posix.join(root, file));
  return ts.createProgram([...new Set([...(parsed?.fileNames ?? []), ...asked])], options);
}

const lineOf = (source, node) => source.getLineAndCharacterOfPosition(node.getStart(source)).line + 1;

/** Where a source declares a symbol; nowhere for a plain parameter, which can share the line of its function. */
function definitionsOf(symbol) {
  const isPlain = (node) => ts.isParameter(node) && !ts.isParameterPropertyDeclaration(node, node.parent);
  return (symbol.declarations ?? []).filter((node) => !isPlain(node)).map((declaration) => {
    const source = declaration.getSourceFile();
    const name = ts.getNameOfDeclaration(declaration) ?? declaration;
    return [path.posix.relative(root, source.fileName), lineOf(source, declaration), lineOf(source, name)];
  });
}

/** The `new` that a name is the callee of. */
function constructionOf(name) {
  const callee = ts.isPropertyAccessExpression(name.parent) && name.parent.name === name ? name.parent : name;
  return ts.isNewExpression(callee.parent) && callee.parent.expression === callee ? callee.parent : undefined;
}

/** Whether a name is the one that its parent is written for, as `"value"` is in `box["value"]` and `{ "value": 1 }`. */
function isNameOfParent(name) {
  const { parent } = name;
  if (ts.isElementAccessExpression(parent)) return ts.isStringLiteralLike(name) && parent.argumentExpression === name;
  return (parent.propertyName ?? parent.name) === name;
}

/** The type whose member a name is: of the value before a dot, of a pattern, or the one a literal is written for. */
function ownerOf(checker, name) {
  const { parent } = name;
  if (!isNameOfParent(name)) return undefined;
  if (ts.isAccessExpression(parent)) return checker.getTypeAtLocation(parent.expression);
  if (ts.isObjectBindingPattern(parent.parent)) return checker.getTypeAtLocation(parent.parent);
  if (ts.isObjectLiteralExpression(parent.parent)) return checker.getContextualType(parent.parent);
  return undefined;
}

/** The symbols a name stands for: a shorthand is a key and a value, a name of a pattern a member and a local. */
function symbolsOf(checker, name, owner) {
  const { parent } = name;
  const found = [checker.getSymbolAtLocation(name)];
  if (ts.isShorthandPropertyAssignment(parent)) found.push(checker.getShorthandAssignmentValueSymbol(parent));
  if (ts.isExportSpecifier(parent)) found.push(checker.getExportSpecifierLocalTargetSymbol(parent));
  if (owner) found.push(...(owner.isUnion() ? owner.types : [owner]).map((type) => type.getProperty(name.text)));
  const construction = constructionOf(name);
  if (construction) found.push(checker.getResolvedSignature(construction)?.declaration?.symbol);
  return found
    .filter(Boolean)
    .map((symbol) => (symbol.flags & ts.SymbolFlags.Alias ? checker.getAliasedSymbol(symbol) : symbol));
}

function answer(checker, name) {
  const owner = ownerOf(checker, name);
  const symbols = symbolsOf(checker, name, owner);
  let reason = null;
  if (owner && owner.flags & ts.TypeFlags.Any) {
    reason =
      owner.intrinsicName === "error"
        ? "the type of its value is not found, as where a package is not installed"
        : "the type of its value is any";
  } else if (!symbols.length) {
    reason = owner ? "the type of its value has no such member" : "no file of its project declares the name";
  } else if (symbols.some((symbol) => checker.isUnknownSymbol(symbol))) {
    reason = "the module it is imported from is not found";
  }
  return { definitions: symbols.flatMap(definitionsOf), reason };
}

function answerFile(checker, source, file, asked) {
  const written = new Map([...asked.keys()].map((line) => [line, []]));
  const visit = (node) => {
    if (ts.isMemberName(node) || (ts.isStringLiteralLike(node) && isNameOfParent(node))) {
      written.get(lineOf(source, node))?.push(node);
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  for (const [line, names] of asked) {
    const here = written.get(line);
    for (const name of names) {
      const spelled = here.filter((node) => node.text.replace("#", "") === name);
      const answers = (spelled.length ? spelled : here).map((node) => answer(checker, node));
      const reason = answers.length ? answers.find((each) => each.reason)?.reason : "the line writes no name";
      print([file, line, name], answers.flatMap((each) => each.definitions), reason ?? null);
    }
  }
}

function print(place, definitions, reason) {
  const distinct = new Map(definitions.map((definition) => [definition.join(), definition]));
  process.stdout.write(`${JSON.stringify([place, [...distinct.values()], reason])}\n`);
}

const projects = Map.groupBy(questions.keys(), (file) => nearestConfig(path.posix.dirname(file)));
for (const [config, files] of projects) {
  const program = programOf(config, files);
  const checker = program.getTypeChecker();
  for (const file of files) {
    const source = program.getSourceFile(path.posix.join(root, file));
    if (source) {
      answerFile(checker, source, file, questions.get(file));
      continue;
    }
    for (const [line, names] of questions.get(file)) {
      for (const name of names) print([file, line, name], [], "its project does not read the file");
    }
  }
}
