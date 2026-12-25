<h1 align="center"><img src="app/icons/launcher.svg" width="32" height="32" alt=""> MKX Hub</h1>

<p align="center">
  <strong>English</strong> · <a href="README.ru.md">Русский</a>　·　<a href="https://github.com/scroger/mkx-hub/releases/download/v1.0.0-beta.1/MKX-Hub-v1.0.0-beta.1.zip"><strong>Download the Windows beta</strong></a>　·　<a href="FEATURES.md">User guide</a>
</p>

**MKX Hub** saves your Mortal Kombat X matches. Find a fight, replay it in the game and step through it frame by frame to see how your opponent got past your guard.

- **Match history.** Search by opponent, fighter or variation. The hub groups consecutive matches against the same player into a set and keeps score.
- **Replays.** Change speed, pause and share a replay with friends. You need the game to watch it.
- **Profile.** See your win rate with each fighter and find the matchups you struggle with most.
- **In the game.** Press **Ctrl+1** or click the **right stick (RS)** to open the hub. Press **F1** in menus, replays or practice to see the shortcuts.

[All features and controls](FEATURES.md) · [What’s in the first beta](CHANGELOG.md)

## Installation

You need **Windows 10 or 11 (64-bit)** and **Mortal Kombat X on Steam**.

1. Close the game. Download [MKX-Hub-v1.0.0-beta.1.zip](https://github.com/scroger/mkx-hub/releases/download/v1.0.0-beta.1/MKX-Hub-v1.0.0-beta.1.zip) and [verify the file](#verify-the-download).
2. Extract the entire ZIP into a separate folder **outside the game folder**. Run `MKX-Hub.exe`.
3. When the hub asks to connect to MKX, choose **Install** or **Connect**. To enable recording, playback and the overlay, the hub adds a loader to the game folder or uses the existing one.
4. Select **Play**. Keep the hub open or minimize it. After your fight, open **Match History** and select **▶** next to the match.

The hub saves all supported matches by default. Change this under **Settings → Match History → Save replays**. To get future betas, enable update checks and **Beta releases** under **Settings → Application**.

**Your online match history won’t carry over if you reinstall Windows or move the hub to another PC.**

## Verify the download

Download [SHA256SUMS](https://github.com/scroger/mkx-hub/releases/download/v1.0.0-beta.1/SHA256SUMS) into the same folder as the ZIP. Open that folder in File Explorer. Type `powershell` in the address bar and press **Enter**. Paste this command into the new window and press **Enter**.

```powershell
(Get-FileHash .\MKX-Hub-v1.0.0-beta.1.zip -Algorithm SHA256).Hash
```

Open `SHA256SUMS` in Notepad. Compare the result with the code to the left of your ZIP’s name. Uppercase and lowercase letters count as the same. If the values differ, do not run the hub.

Windows may display a [SmartScreen warning](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation). This beta has no Windows publisher signature. Keep your protection on.

<details>
<summary>Verify the release signature and GitHub build</summary>

Install [minisign](https://jedisct1.github.io/minisign/) and save [SHA256SUMS.minisig](https://github.com/scroger/mkx-hub/releases/download/v1.0.0-beta.1/SHA256SUMS.minisig) next to `SHA256SUMS`.

```powershell
minisign -Vm SHA256SUMS -P RWSYufJBykxTNhRQkdAbqyWUcdvbuJlmShsFaaHgyWhjH8jWS5pTRzve
```

The signature must verify and the trusted comment must say `MKX Hub 1.0.0-beta.1`. If either check fails, do not run the file. [Project public keys](keys/)

With [GitHub CLI](https://cli.github.com/manual/gh_attestation_verify), you can also check that the ZIP was built from this repository.

```powershell
gh attestation verify MKX-Hub-v1.0.0-beta.1.zip --repo scroger/mkx-hub
```

</details>

## Build from source

<details>
<summary>Build the ZIP on Windows</summary>

Install [Git for Windows](https://gitforwindows.org/), [Rust](https://rustup.rs/), Visual Studio C++ Build Tools with the Windows SDK and [7-Zip](https://www.7-zip.org/). Make sure Git Bash can run `cargo` and `7z`, then run these commands.

```bash
git clone --branch v1.0.0-beta.1 --depth 1 https://github.com/scroger/mkx-hub.git
cd mkx-hub
cargo build --release --workspace --locked
./scripts/package.sh 1.0.0-beta.1
```

The script downloads and verifies Ultimate ASI Loader. Find your ZIP in `dist`. Each build clears that folder first.

</details>

## Bugs and ideas

[Report a bug](https://github.com/scroger/mkx-hub/issues/new?template=bug_report.yml) · [Suggest a feature](https://github.com/scroger/mkx-hub/issues/new?template=feature_request.yml)

Tell us your hub version, what you clicked and what happened. Both forms are also available under **About** in the hub.

## Contribute

Test a new release, help with translations or propose a code change. [How to contribute](CONTRIBUTING.md)

## License

MKX Hub is licensed under [GPL-3.0 or later](LICENSE). [Third-party notices](THIRD-PARTY.txt)

MKX Hub is an unofficial project. It is not affiliated with Warner Bros. or NetherRealm Studios.
