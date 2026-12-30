# kartta-lang-proto

Protocol Buffers for the kartta code graph: the messages, enums, services and RPCs of `.proto` files.

`Proto` implements the `kartta_lang::Language` contract with a reader of its own that follows protoc's parser
statement by statement, so it needs no grammar. It claims every file whose extension is `proto`, in any case. Its
family is `proto`, which no other language joins.

## What a file extracts to

A message, a group, an enum, a service, a field, a map field, an extension, an enum value and an RPC are symbols. A
message or a group is a struct symbol, an enum an enum, a service an interface and an RPC a method of it. A field, a map
field, a field of a `oneof` and an extension are fields, and an enum value is an enum variant.

A definition is qualified by the file's package and the messages around it, `fx.Outer.Inner`, as protoc names it. A
member's owner is the simple name of what declares it. An enum value is qualified as a sibling of its enum, `fx.RED` for
`RED` in `fx.Color`, and its owner is the enum.

The package makes no symbol of its own, and neither does a `oneof`, whose fields belong to its message. A group declares
a message of its name and a field of that name in lower case.

A message or an enum is exported unless it is written `local`, or the file's edition keeps it local. That is a nested
one from edition 2024, and any one not written `export` from edition 2026. Its fields, enum values and RPCs follow it.

## Calls and uses

A type that a field, a map field's value, an `extend` or an RPC's argument or result names is a use of the type. A
group's field uses the message the group declares.

A name the file declares is read as protoc reads it, from the scope of what names it outward, and the use binds that
definition. A name of another file binds the definition of that name in the files its imports name. A dotted name binds
the one whose scope ends with what the name writes before its last part: `types.Token` binds a `Token` of a package
`fx.types`.

A scalar type, `int32` or `string`, names nothing. An option and a default value record no use, so no use reaches an
extension that an option names. The language makes no call.

## Resolution

protoc opens an import below one of the roots its `--proto_path` flags name. A build file or a `buf.yaml` states those
roots and the tree does not, so an import names the file whose path ends with the import's path at a directory boundary.
Where several files end so, the one that shares the most leading directories with the importing file is named, and none
where that leaves a tie.

Where no file ends so, the import names the file whose path does once one Go major-version directory, `v2` or higher, is
left out: `x/api/kv.proto` names `x/api/v3/kv.proto`. A vendored Go module sits below that directory, and the imports
between its files need not spell it. Several such files are told apart by the same rule.

An import that names no file of the repository, such as Google's well-known types, is an import as written. An
`import public`, `weak` or `option` is an import as any other.

An RPC is an entry point, since a client calls it over the wire. A file whose opening
comments say that a tool generated it is generated code.

## Fingerprint

The fingerprint covers the crate's version and source, so a cache keeps the extractions of each build of this crate
apart.
