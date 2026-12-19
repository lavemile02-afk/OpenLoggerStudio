# Example driver for the OLS platform trial.

Speaks a simple line protocol over the serial transport to a simulated logger:

- `ID?` answers `VENDOR|MODEL|SERIAL|FIRMWARE`
- `STAT?` answers `VENDOR|battery=<pct>|memory=<pct>|<state>`
- `READ?` answers `REC <n>\n` followed by `<n>` raw bytes of a recording

The raw recording format is defined by this driver (text lines `<t-us>,<value>`),
not by the platform: OLS extracts, it does not process.

Capabilities exercised: `identify`, `status`, `download`, `decode`.