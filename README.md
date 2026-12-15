# Tank Pro Manager

A desktop editor for the M-VAVE Tank Pro guitar processor. Edit presets, reorder effects, load NAM captures and manage full backups. This is an independent project.

For REAPER note mapping, scenes and automation, download the separate [Tank Pro MIDI CLAP plug-in](https://github.com/KristjanKruusPriv/tank-pro-midi/releases/latest).

[Download the latest release](https://github.com/KristjanKruusPriv/tank-pro-manager/releases/latest)

- **Windows x64** — open TankProTool.exe.
- **macOS** — choose arm64 for Apple Silicon or x86_64 for Intel, unzip and move TankProTool.app to Applications. The app is ad hoc signed and has no Apple notarization.
- **Ubuntu x86_64** — extract the tar.gz and run TankProTool. Install `sudo apt install libxkbcommon-x11-0 libportaudio2` for keyboard and audio support and ensure your user has access to ALSA MIDI.

Close M-EFCS before connecting. Backups are stored under Documents/TankProTool/backups. To share a full backup, zip its folder with manifest.json, settings.bin, all preset files and the models folder.

**Full restore is experimental and requires firmware 40.** Importing a backup copies it locally. Restore entire pedal overwrites stored presets, DS, amps, cabinets and settings after making a safety backup. Only restore trusted files. Keep the pedal powered and connected until verification finishes. A failed operation can leave a partial restore. The full sequence has been tested with simulated hardware only.

## Build from source

Install Rust stable and Python 3.12. On Windows create a .venv with Python and run packaging/build.ps1. On macOS or Ubuntu activate a virtual environment, install with `python -m pip install '.[build]'` and run `bash packaging/build-unix.sh`. See .github/workflows/desktop.yml for Linux dependencies. Optional stem separation needs a separate Python 3.12 installation and downloads its engine on first setup.

