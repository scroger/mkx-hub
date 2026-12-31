<h1 align="center"><img src="app/icons/launcher.svg" width="32" height="32" alt=""> MKX Hub</h1>

<p align="center">
  <strong>English</strong> · <a href="README.ru.md">Русский</a>　·　<a href="https://github.com/scroger/mkx-hub/releases/download/v1.0.0-rc.3/MKX-Hub-v1.0.0-rc.3-Setup.exe"><strong>Download RC3 for Windows</strong></a>　·　<a href="FEATURES.md">User guide</a>
</p>

**MKX Hub** saves your Mortal Kombat X matches. Find a fight, replay it in the game and step through it frame by frame to see how your opponent got past your guard.

- **Match history.** Search by opponent, fighter or variation. The hub groups consecutive matches against the same player into a set and keeps score.
- **Replays.** Change speed, pause and share a replay with friends. You need the game to watch it.
- **Profile.** See your win rate with each fighter and find the matchups you struggle with most.
- **Mods and skins.** Drop a ZIP or files on **Mods** to add them. Install mods, check for conflicts and disable them before playing online.
- **In the game.** Press **Ctrl+1** or click the **right stick (RS)** to open the hub. Press **F1** in menus, replays or practice to see the shortcuts.

[All features and controls](FEATURES.md) · [What’s new](CHANGELOG.md)

## Installation

You need **Windows 10 or 11 (64-bit)** and **Mortal Kombat X on Steam**.

**Already on beta.2, beta.3, RC1 or RC2?** Close MKX. In the hub, go to **Settings → Application**, select **Automatic**, enable **Beta releases** and select **Check now**. Restart the hub after the update downloads. [More about updates](FEATURES.md#files).

1. Close MKX. [Download the installer](https://github.com/scroger/mkx-hub/releases/download/v1.0.0-rc.3/MKX-Hub-v1.0.0-rc.3-Setup.exe) and [verify it](#verify-the-download).
2. Run `MKX-Hub-v1.0.0-rc.3-Setup.exe` and select **Install**. Once setup finishes, open **Start → MKX Hub**.
3. If the hub asks to connect to MKX, select **Install** or **Connect**. This enables automatic recording, replay playback and the overlay.
4. Select **Play**. Keep the hub open or minimize it. After your fight, select **▶** next to the match in **Match History**.

**Moving from beta.1?** Before installing, right-click the hub icon by the clock and select **Exit**. Keep your old folder. If the hub finds your library on first launch, select **Copy**. Check your match history in the new version before deleting the old folder.

**To uninstall**, close the game. Mods remain in the MKX folder when you uninstall the hub. To remove them too, disable them under **Mods** first. Exit the hub from the system tray. In Windows Settings, open **Apps**, find **MKX Hub** and select **Uninstall**. Your [history, replays and settings](FEATURES.md#files) stay on this PC.

The hub saves all supported matches by default. Change this under **Settings → Match History → Save replays**. To get preview releases, enable update checks and **Beta releases** under **Settings → Application**.

**Your online match history won’t carry over if you reinstall Windows or move the hub to another PC.**

## Verify the download

Open the download folder in File Explorer. Enter `powershell` in the address bar and press **Enter**. Run this command.

```powershell
(Get-FileHash .\MKX-Hub-v1.0.0-rc.3-Setup.exe -Algorithm SHA256).Hash
```

Compare the result with the SHA-256 next to the file on the [release page](https://github.com/scroger/mkx-hub/releases/tag/v1.0.0-rc.3). If the values differ, do not run the file.

Windows may display a [SmartScreen warning](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation). The installer has no Windows publisher signature. Keep your protection on.

<details>
<summary>Verify the release signature and GitHub build</summary>

Install [minisign](https://jedisct1.github.io/minisign/). For the installer, save the [signature](https://github.com/scroger/mkx-hub/releases/download/v1.0.0-rc.3/MKX-Hub-v1.0.0-rc.3-Setup.exe.minisig) next to the EXE.

```powershell
minisign -Vm MKX-Hub-v1.0.0-rc.3-Setup.exe -P RWSYufJBykxTNhRQkdAbqyWUcdvbuJlmShsFaaHgyWhjH8jWS5pTRzve
```

The signature must verify and the trusted comment must say `MKX Hub 1.0.0-rc.3`. If either check fails, do not run the file. [Project public keys](keys/)

With [GitHub CLI](https://cli.github.com/manual/gh_attestation_verify), you can also check that the installer was built from this repository.

```powershell
gh attestation verify MKX-Hub-v1.0.0-rc.3-Setup.exe --repo scroger/mkx-hub
```

</details>

## Build from source

<details>
<summary>Build the ZIP on Windows</summary>

Install [Git for Windows](https://gitforwindows.org/), [Rust](https://rustup.rs/), Visual Studio C++ Build Tools with the Windows SDK and [7-Zip](https://www.7-zip.org/). Make sure Git Bash can run `cargo` and `7z`, then run these commands.

```bash
git clone --branch v1.0.0-rc.3 --depth 1 https://github.com/scroger/mkx-hub.git
cd mkx-hub
cargo build --release --workspace --locked
./scripts/package.sh 1.0.0-rc.3
```

For a custom build, set the optional `MKX_WB_PRIMARY` environment variable to a public IPv4 address before building. Without it, you can enter a relay address in Settings.

The script downloads and verifies Ultimate ASI Loader. Find your ZIP in `dist`. Each build clears that folder first.

To build the installer on Linux, install NSIS, unzip and Python 3. With the ZIP already in `dist`, run `./scripts/setup.sh 1.0.0-rc.3` from the repository root.

</details>

## Bugs and ideas

[Report a bug](https://github.com/scroger/mkx-hub/issues/new?template=bug_report.yml) · [Suggest a feature](https://github.com/scroger/mkx-hub/issues/new?template=feature_request.yml)

Tell us your hub version, what you clicked and what happened. Both forms are also available under **About** in the hub.

## Contribute

Test a new release, help with translations or propose a code change. [How to contribute](CONTRIBUTING.md)

## License

MKX Hub is licensed under [GPL-3.0 or later](LICENSE). [Third-party notices](THIRD-PARTY.txt)

MKX Hub is an unofficial project. It is not affiliated with Warner Bros. or NetherRealm Studios.
