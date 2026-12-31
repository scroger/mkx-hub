# What’s new in MKX Hub

**English** · [Русский](CHANGELOG.ru.md)

## [Unreleased]

## [1.0.0-rc.3] — 2026-12-31

### Highlights

- If MKX rooms won't open, go to Settings → Game → Online Play and turn on the relay. Choose the MKX Hub server or enter your own server’s IP address. This option is off by default.
- If updates are enabled, the hub checks in the background on every launch. In automatic mode it tells you when the new version will install. Notify only mode skips the download.
- To get RC3 from an older version, enable Beta releases in Application settings and select Check now.

## [1.0.0-rc.2] — 2026-12-30

### Highlights

- Install and disable mods and skins on the Mods tab. Drop a ZIP, folder or files into the hub to add them to your library.
- The hub warns about conflicts and backs up original files. Disabling a mod restores those files.
- The hub lists active mods before MKX starts. Mods stay installed after you close the hub.

### Mod library

- Installed mods and the library appear in separate tables. Both tables have collapsible groups for mods, skins, arenas, effects, interface, sounds and music.
- The hub skips duplicates and detects manual installations and removals. You can rename mods that came without a manifest.
- The hub checks dependencies before installation. The launch dialog shows mod requirements and the authors’ notes on online play.
- The hub checks local Steam data first when verifying original files. If Rescan game finds a problem, the hub suggests how to fix it.
- Switch Frame Lab versions in your library. With the original Frame Lab 1.0, Help and Settings show shortcuts for replays and frame data.

### For mod authors

- The `mkxmod.json` manifest can specify installation steps, dependencies, compatibility, author, description and links. The hub creates a manifest in the library for mods that lack one.
- Guides and eight templates are available in the hub and as a separate ModKit archive.

## [1.0.0-rc.1] — 2026-12-27

### Highlights

- Match History groups King of the Hill and Survivor matches into separate sessions by mode. Each session shows your score and a timeline, even when opponents change.
- The home page lists your 10 most recent online matches. Select a result to focus that match in the list.
- Import recordings by folder and filter by match type. Select Player 1 to appear on the left.
- In Settings → Game, enable “Start the hub with MKX” to open the hub in the tray. With third-party mods, open the hub first.

### Match History and profiles

- Summary and Filters share one panel. Reset clears only the filters in the current list.
- Search for opponents in Sets. The Matchups tab keeps your selection across tabs and shows recent matches once you choose a fighter or an opponent.
- Lists show the visible row range and the last known player name. Group arrows and scores use the regular text color. A crown marks King of the Hill and Survivor sessions.

### Startup and updates

- The Getting ready window appears even on quick launches. The hub connects to the recordings folder in the background.
- Both beta.2 and beta.3 can update directly to RC1. The hub downloads the app ZIP automatically. For a first installation, download Setup.exe. Copies on network drives can only check for updates.
- The notification and report show when the error occurred. The hub stays responsive while File Explorer shows the ZIP and the browser opens GitHub.

## [1.0.0-beta.3] — 2026-12-26

### Highlights

- The hub can use the installer for future updates. Users upgrading from beta.2 do not need to download a ZIP manually.
- Choose whether to use MKX Frame Lab 1.0 when launching MKX from the hub. Install the mod separately.
- Frame Lab data is available in replays opened from the hub or the game’s recent matches. The experimental core adds the mod’s own panel, hitboxes and player selection with F10.
- The F1 guide shows shortcuts for the connected Frame Lab mod.
- If MKX has ASI mods but no loader, the hub can temporarily disable the mods and connect for one session.
- If Windows denies access to the game, the hub suggests checking launch permissions and logs the error code.

### Before playing online

Close MKX and start it from the hub without Frame Lab. Entering the online menu does not unload the mod.

## [1.0.0-beta.2] — 2026-12-25

### Highlights

- The Windows installer adds MKX Hub to the Start menu.
- Installed and unpacked copies share settings, match history and replays on the same PC.
- On first launch the hub offers to copy your previous library. The original files stay in place.
- With MKX closed, a verified game connection follows the copy of the hub you open.

## [1.0.0-beta.1] — 2026-12-25

### Highlights

- Automatic replay recording for all matches or online matches only. Match history is available even when recording is off.
- Search by opponent, fighter or variation. Favorites and automatic grouping of matches into sets.
- In-game replay playback with speed controls, pause and frame-by-frame review.
- Player profiles with wins and losses by fighter, variation and opponent.
- In-game overlay on Ctrl+1 or right stick click. Shortcut guide on F1.
- Frame advantage on hit and on block in replays and offline practice.
