# Conn

A Windows task manager with manual per-app resource controls.

**Warning: Conn can slow, freeze or crash the PC, and unsaved work can be
lost. It changes Windows, security software and protected games too, which can
cause a blue screen or an account ban. There are no guardrails.** Conn does not
overclock.

## Status

App build: all pages, controls, background service, taskbar and
small monitors, quick panel, 15 languages and an installer. A Windows build
machine runs the tests and the self test; hardware readings such as fans and RAM
timings have not been tried on a real PC. GPU priority is proven with two windows side by side, not with
a game in front, and did nothing in a later run on the same card. The GPU limit
and card clock controls are new and not yet tried on a real card. No release is published. Run it as described in
[docs/CONN-APP.txt](docs/CONN-APP.txt).

| Folder | What |
| --- | --- |
| `crates/conn-app` | The Conn window |
| `crates/conn-core` | What Conn reads, what you may ask, and how it is applied |
| `crates/conn-power` | The controls: caps, priority, restore list, hang rules |
| `crates/conn-proof` | The test program that tries each control on copies of itself |
| `crates/conn-release` | Makes signing keys and signs a release for the updater |
| `packaging` | The installer and the winget files |
| `vendor` | GPUI's Windows renderer, with one change for software drawing |

To run the test, see [docs/HOW-TO-RUN.txt](docs/HOW-TO-RUN.txt). To make a
release, see [docs/RELEASING.txt](docs/RELEASING.txt).

## License

[MIT](LICENSE). No warranty.
