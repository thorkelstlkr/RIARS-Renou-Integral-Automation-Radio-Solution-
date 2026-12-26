# RIARS DJ for Android: notes of each version

RIARS DJ for Android has its own versions, apart from those of RIARS. The version is
`riarsDjVersion` in `android/gradle.properties`; how to publish one is in `docs/android-dj.md`.

## 0.1.0

The first published version, in beta. A remote DJ or a reporter goes on air from the phone in a station that is somewhere else.

- **Four kinds of station:** RIARS Server (with a DJ code), RIARSCast, AzuraCast and any Icecast. The connection to RIARS is always encrypted.
- **DJ or Reporter (low latency).** With RIARS Server or RIARSCast the reporter's voice arrives in tenths of a second and the headphones carry what goes out on air, so they can talk with the studio.
- **A live console on the phone:** the microphone and twelve buttons for jingles, beds and IDs kept on the phone (once, loop, or a bed that ducks under the microphone), with the buttons in the headphones.
- **Five pages of tips before the first time:** headphones and microphone, DJ or Reporter, coverage and calls, phone or desktop, and the buttons.
- **It never goes on air by itself.** With the screen off it keeps going; after a change of network it connects again.

Android 8 or newer. The APK is signed with the key of RIARS DJ: a test build installed before must be uninstalled first, once.
