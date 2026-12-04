## Which download?

| Your computer | Download |
|---|---|
| Windows (Intel/AMD) | `…-windows-x86_64.zip` |
| Windows on ARM | `…-windows-arm64.zip` |
| Mac with Apple silicon (M1 and later) | `…-macos-arm64.tar.gz` |
| Mac with an Intel chip | `…-macos-x86_64.tar.gz` |
| Linux (Intel/AMD) | `…-linux-x86_64.tar.gz` |

Unpack it and run `apple2gs ROM.bin [disk images...]` (`apple2gs.exe` on Windows). **You must supply the Apple IIGS ROM 03
and any disks yourself: they are Apple's and are not included.** The
[README](https://github.com/harrowm/apple2gs-rs#readme) says where to get them and how to install System 6 onto a hard disk.
`SHA256SUMS.txt` has the checksums.

## Requirements

* **Linux:** glibc 2.35 or newer (Ubuntu 22.04 or later, Debian 12 or later, Fedora 36 or later), the ALSA sound library (`libasound2`) and an X11 or Wayland desktop.
* **macOS:** the program is not signed, so run `xattr -cr` on the unpacked folder once, or right-click and choose Open.
* **Windows:** Windows 10 or 11. SmartScreen may warn about an unrecognised app: choose *More info*, then *Run anyway*.

## What changed
