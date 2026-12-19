# Archive entry format, version 1

One file holds one readout: the untouched bytes read from a device and what is known about
the readout. Everything else is derived from it. Implemented by `core-archive`.

## Layout

Integers are big-endian.

| Size | Content |
|---|---|
| 8 | magic `OLSARCH` followed by a zero byte |
| 2 | format version, `1` |
| 4 | header length `h`, at most 1 MiB |
| `h` | header: a JSON object in UTF-8 |
| 8 | raw length `n`, at most 256 MiB |
| `n` | raw bytes, as read |
| 32 | SHA-256 of every byte before it |

Nothing may follow the checksum.

## Header fields

| Field | Type | Meaning |
|---|---|---|
| `driver_id` | text | driver that can decode the raw bytes |
| `driver_version` | text | version of that driver at the readout |
| `device_model` | text or null | |
| `device_serial` | text or null | |
| `read_at_us` | integer | computer clock at the readout, microseconds since 1970 UTC |
| `device_clock_us` | integer or null | device clock at the same moment |

A reader ignores fields it does not know. A change that an old reader must not ignore needs a
new format version.

## Storage

    <data folder>/<serial>/<readout time as YYYYMMDDThhmmssZ>.olsa

The folder name keeps only ASCII letters, digits, `-` and `_` of the serial number, and is
`unknown` when nothing is left. A taken name gets `-2`, `-3` and so on.

An entry is written to a temporary file, then linked under its final name: it appears whole or
not at all, and never replaces a file. On volumes without hard links the final file is created
directly (exclusively), so a power cut can leave it partial; the checksum then rejects it.

There is no index file: the folder is the index, and one can be rebuilt from the entries.

## Errors

A file that is not an entry, has an unknown version, is cut short, has extra bytes, does not
match its checksum or has an unreadable header is refused with an error naming the cause.
