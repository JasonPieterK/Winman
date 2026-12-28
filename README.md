# Conn

A Windows task manager with manual per-app resource controls.

**Warning: Conn can slow, freeze or crash the PC, and unsaved work can be
lost.** Conn does not overclock.

## Status

Stage 1: a proof test of the controls. There is no app yet.

| Folder | What |
| --- | --- |
| `crates/conn-power` | The controls: caps, priority, restore list, hang rules |
| `crates/conn-proof` | The test program that tries each control on copies of itself |

To run the test, see [docs/HOW-TO-RUN.txt](docs/HOW-TO-RUN.txt).

## License

[MIT](LICENSE). No warranty.
