# Conventions

## Language

Code, identifiers, comments, log and error messages, file and package names, and the base
user interface are in English. User-visible strings go through translation resource files
from the first screen.

Glossary of the core concepts: `Protocol`, `Driver`, `Matcher`, `Device`, `Shuttle`,
`Station`, `ReadMachine`, `Model`, `Family`, `Archive`, `Launch`, `Stop`. Transport calls are
named `send_feature` and `read_report`.

## Architecture

- OLS names no maker and holds no file or device format: each one is an extension.
- Protocol state machines do no I/O: they produce commands and consume responses.
- Pure crates (model, units, pipeline, export, format, sensors) do no I/O at all.
- The raw image is archived first; every other output is derived from it.
- Files are written atomically and existing files are never overwritten.
- The application works offline.

## Errors

Libraries never panic: no `unwrap`, `expect` or `panic!` outside tests (enforced by Clippy).
Each crate returns its own typed error, and every error belongs to one of these categories:

| Category | Meaning |
|---|---|
| `DeviceNotFound` | The device is absent or was unplugged. |
| `Timeout` | No answer within the time limit. |
| `InvalidResponse` | The device answered something unexpected. |
| `CorruptData` | A file or memory image cannot be decoded. |
| `OperationNotPermitted` | The operation is not allowed for this model or validation level. |
| `Io` | The file system or operating system failed. |

Every wait has a time limit and every retry loop has a maximum count. An error message says
what failed and on which input, without personal data.

## Tests

- Tests come before or with the code.
- Expected values come from reference data, never from a constant tuned to make a test pass.
- A mismatch stops the work until its cause is understood.

## Dependencies

Every direct dependency is justified in `dependencies.md` in the same commit that adds it:
what it does, why it is not written here, and its license. `cargo verify` must stay green.

## Decisions

One dated line per decision in `decisions.md`.

## Done means

Tests written and passing, `cargo verify` green, no possible panic on invalid input, and a
short description of what was delivered.
