# Conn

A Windows task manager with manual per-app resource controls.

**Warning: Conn can slow, freeze or crash the PC, and unsaved work can be
lost.** Conn does not overclock.

## Status

App build: all pages, controls, hang guard, background service, taskbar and
small monitors, 15 languages and an installer. Not run on a real PC since the
last test runs. GPU priority is proven with two windows side by side, not with
a game in front. No release is published. Run it as described in
[docs/CONN-APP.txt](docs/CONN-APP.txt).

| Folder | What |
| --- | --- |
| `crates/conn-app` | The Conn window and the hang guard |
| `crates/conn-core` | What Conn reads, what you may ask, and how it is applied |
| `crates/conn-power` | The controls: caps, priority, restore list, hang rules |
| `crates/conn-proof` | The test program that tries each control on copies of itself |
| `crates/conn-release` | Makes signing keys and signs a release for the updater |
| `packaging` | The installer and the winget files |

To run the test, see [docs/HOW-TO-RUN.txt](docs/HOW-TO-RUN.txt).

## License

[MIT](LICENSE). No warranty.
