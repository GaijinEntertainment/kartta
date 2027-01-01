// usage: dotnet probe.dll <tree> <packs> < <questions>
// A question is a line [file, line, name]; its answer the line [[file, line, name], [definition, ...], reason], as
// harness/lib/judge.py reads it. A definition is [file, first line, line of its name]. <packs> is the directory of an
// SDK's reference assemblies.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

var root = args[0];
var sources = Directory.EnumerateFiles(root, "*.cs", SearchOption.AllDirectories).AsParallel().AsOrdered()
    .Select(path => CSharpSyntaxTree.ParseText(File.ReadAllText(path), Build.Options, Relative(path))).ToList();
var references = Directory.EnumerateDirectories(args[1], "*.Ref")
    .SelectMany(pack => Directory.EnumerateFiles(pack, "*.dll", SearchOption.AllDirectories))
    .Where(path => path.Contains(Path.DirectorySeparatorChar + "ref" + Path.DirectorySeparatorChar))
    .Select(path => MetadataReference.CreateFromFile(path));
var compilation = CSharpCompilation.Create("tree",
    sources.Append(CSharpSyntaxTree.ParseText(Build.ImplicitUsings, Build.Options)), references,
    new CSharpCompilationOptions(OutputKind.DynamicallyLinkedLibrary, allowUnsafe: true));
var treeOf = sources.ToDictionary(source => source.FilePath);

var questions = new List<(string File, int Line, string Name)>();
for (string line; (line = Console.ReadLine()) != null;)
{
    var question = JsonSerializer.Deserialize<JsonElement>(line);
    questions.Add((question[0].GetString(), question[1].GetInt32(), question[2].GetString()));
}
foreach (var asked in questions.GroupBy(question => question.File))
{
    if (!treeOf.TryGetValue(asked.Key, out var source))
    {
        foreach (var (file, line, name) in asked) Print(file, line, name, [], "the tree holds no such file");
        continue;
    }
    var model = compilation.GetSemanticModel(source);
    var lines = asked.Select(question => question.Line).ToHashSet();
    var written = source.GetRoot().DescendantNodes().SelectMany(Written).Where(name => lines.Contains(name.Line))
        .ToLookup(name => name.Line);
    foreach (var (file, line, name) in asked)
    {
        var spelled = written[line].Where(each => each.Name == name).ToList();
        var answers = (spelled.Count > 0 ? spelled : written[line]).Select(each => Answer(model, each.Node)).ToList();
        var reason = answers.Count == 0 ? "the line writes no name, as under an #if that the build leaves out"
            : answers.Select(each => each.Reason).FirstOrDefault(each => each != null);
        Print(file, line, name, answers.SelectMany(each => each.Definitions).Distinct(), reason);
    }

    // A construction stands at its type's name, and one that writes no name, as new() and base(), under each name of
    // its line.
    IEnumerable<(string Name, int Line, SyntaxNode Node)> Written(SyntaxNode node) => node switch
    {
        ObjectCreationExpressionSyntax made => [(LastName(made.Type), LineOf(made.Type), made)],
        PrimaryConstructorBaseTypeSyntax made => [(LastName(made.Type), LineOf(made.Type), made)],
        ImplicitObjectCreationExpressionSyntax or ConstructorInitializerSyntax =>
            lines.Contains(LineOf(node)) ? [(Constructed(model, node), LineOf(node), node)] : [],
        SimpleNameSyntax { IsVar: false } name => [(name.Identifier.ValueText, LineOf(name), name)],
        _ => [],
    };
}

string Relative(string path) => Path.GetRelativePath(root, path).Replace('\\', '/');

static int LineOf(SyntaxNode node) => node.GetLocation().GetLineSpan().StartLinePosition.Line + 1;

static string LastName(TypeSyntax type) => type.DescendantNodesAndSelf(node => node is not TypeArgumentListSyntax)
    .OfType<SimpleNameSyntax>().LastOrDefault()?.Identifier.ValueText;

static string Constructed(SemanticModel model, SyntaxNode node) =>
    model.GetSymbolInfo(node) is var info && (info.Symbol ?? info.CandidateSymbols.FirstOrDefault()) is { } made
        ? made.ContainingType.Name : null;

static (IEnumerable<(string, int, int)> Definitions, string Reason) Answer(SemanticModel model, SyntaxNode node)
{
    var info = model.GetSymbolInfo(node);
    if (info.Symbol == null)
    {
        return ([], info.CandidateReason == CandidateReason.None
            ? "its symbol is not found, as where a package is not installed"
            : $"no one symbol: {info.CandidateReason}");
    }
    var symbol = info.Symbol.OriginalDefinition;
    ISymbol[] named = symbol switch
    {
        // A parameter can share the line of its method.
        IParameterSymbol { ContainingSymbol: IMethodSymbol { MethodKind: not MethodKind.Constructor } } => [],
        IMethodSymbol { MethodKind: MethodKind.Constructor } made => [made, made.ContainingType],
        IMethodSymbol { PartialImplementationPart: { } body } declared => [declared, body],
        _ => [symbol],
    };
    return (named.SelectMany(DefinitionsOf), null);
}

static IEnumerable<(string, int, int)> DefinitionsOf(ISymbol symbol) =>
    from reference in symbol.DeclaringSyntaxReferences
    let node = reference.GetSyntax()
    let first = node is VariableDeclaratorSyntax { Parent.Parent: BaseFieldDeclarationSyntax field } ? field : node
    let name = symbol.Locations.FirstOrDefault(
        at => at.SourceTree == node.SyntaxTree && node.Span.Contains(at.SourceSpan))
    select (node.SyntaxTree.FilePath, LineOf(first),
        name == null ? LineOf(node) : name.GetLineSpan().StartLinePosition.Line + 1);

static void Print(string file, int line, string name, IEnumerable<(string, int, int)> definitions, string reason) =>
    Console.WriteLine(JsonSerializer.Serialize(new object[] { new object[] { file, line, name },
        definitions.Select(each => new object[] { each.Item1, each.Item2, each.Item3 }), reason }));

static class Build
{
    // The symbols of a current .NET and those that Newtonsoft.Json defines for one, and the SDK's implicit usings: a
    // project file, which sets them, is not read.
    public static readonly CSharpParseOptions Options = new(LanguageVersion.Preview, preprocessorSymbols: (
        "NET NETCOREAPP NET5_0_OR_GREATER NET6_0_OR_GREATER NET7_0_OR_GREATER NET8_0_OR_GREATER NET9_0_OR_GREATER "
        + "NET10_0_OR_GREATER NET11_0_OR_GREATER NETSTANDARD2_0_OR_GREATER HAVE_ASYNC HAVE_LINQ HAVE_DYNAMIC "
        + "HAVE_EXPRESSIONS HAVE_BIG_INTEGER HAVE_ENTITY_FRAMEWORK DNXCORE50 HAVE_COMPONENT_MODEL HAVE_FULL_REFLECTION "
        + "HAVE_DATE_TIME_OFFSET HAVE_CONCURRENT_COLLECTIONS HAVE_ISET HAVE_READ_ONLY_COLLECTIONS HAVE_REGEX_TIMEOUTS "
        + "HAVE_INOTIFY_COLLECTION_CHANGED HAVE_XML_DOCUMENT HAVE_XLINQ").Split(' '));

    public const string ImplicitUsings = """
        global using System; global using System.IO; global using System.Linq; global using System.Collections.Generic;
        global using System.Threading; global using System.Threading.Tasks; global using System.Net.Http;
        """;
}
