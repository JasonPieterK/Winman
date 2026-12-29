# Conn

A Windows task manager with manual per-app resource controls.

**Warning: Conn can slow, freeze or crash the PC, and unsaved work can be
lost.** Conn does not overclock.

## Status

Stage 2, first build: Overview, Controls, Processes and Safety screens, with the
controls that passed the proof test. Run it as described in
[docs/CONN-APP.txt](docs/CONN-APP.txt).

| Folder | What |
| --- | --- |
| `crates/conn-app` | The Conn window and the hang guard |
| `crates/conn-core` | What Conn reads, what you may ask, and how it is applied |
| `crates/conn-power` | The controls: caps, priority, restore list, hang rules |
| `crates/conn-proof` | The test program that tries each control on copies of itself |

To run the test, see [docs/HOW-TO-RUN.txt](docs/HOW-TO-RUN.txt).

## License

[MIT](LICENSE). No warranty.
