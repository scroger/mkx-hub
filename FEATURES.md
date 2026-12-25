# Using MKX Hub

[Installation](README.md) · [Русский](FEATURES.ru.md)

[Recording](#recording) · [Controls](#controls) · [Match history](#match-history) · [Profile](#profile) · [Files](#files) · [Settings](#settings) · [Troubleshooting](#troubleshooting)

## Recording

Open the hub **before launching MKX**. Click **Play** or start the game from Steam. Recording and playback require [game integration](#game-integration).

Under **Settings → Match History → Save replays**, choose which matches you want to watch later.

| Mode | Online match | Local match |
| --- | --- | --- |
| All (default) | History and replay | History and replay |
| Online only | History and replay | History only |
| Off | History only | History only |

History keeps track of players, fighters, arenas and known results. To watch a match, you need its `.mkxr` file. It holds match data, so you need MKX to play it back. Practice, replays and demo fights stay out of your history.

- Keep the hub running until the match ends. You can minimize it to the system tray near the Windows clock. If you quit the hub or turn saving off mid-match, you'll lose that replay. Turn it back on before the next match.
- Even with recording disabled in MKX, the hub asks the game to save the matches you selected. Each one uses a slot in the game's recent matches list. Your MKX setting stays unchanged.

## Controls

Press **Ctrl+1** or click the **right stick (RS/R3)** to open the in-game overlay. Press again to close it. Navigate with the mouse, arrow keys or D-pad. **Enter** or **A** confirms your choice. **Esc** or **B** takes you back.

| Default keys | Action |
| --- | --- |
| F1 | Show your current shortcuts in menus, replays or offline practice |
| F5 / F6 / F7 | Slow down, return to normal speed or speed up. Speeds range from ×0.25 to ×4 |
| F8 | Pause or resume a replay |
| F9 | Advance one frame while paused |
| Ctrl+F1 | **LIVE** updates frame advantage every frame |
| Ctrl+F2 | **FINAL** shows the result once both fighters can act again |
| Ctrl+F3 | **TABLE** shows an estimate from the move list when available, then the measured result. This is the default |
| Ctrl+F4 | Toggle a dark background behind the damage and frame advantage line |

Speed controls work in replays and offline practice. Pause and frame stepping work in replays opened through the hub. Opening the overlay keeps your current speed and pause state. To change shortcuts, go to **Settings → Controls** or use the overlay settings. Picking an assigned key swaps the two actions.

### Reading frame advantage

Turn on **Information** in a replay or damage display in offline practice. The number beside damage tells you who can act first after a hit or block. **+5** means the attacker can act 5 frames earlier. At **−5** the defender can act 5 frames earlier. In practice, the combo counter also shows the result on block, even with damage hidden.

### During a fight

The overlay closes before a real fight. You can reopen it, but **the fight continues**. Only your profile and history are available. You can't change settings, edit recordings or start a replay during a fight. The overlay can stay open during a demo fight.

## Match history

### Find and watch a match

1. Enter a player name, Steam ID or fighter name. Suggestions appear when you select a field and narrow down as you type. You can search for fighters and variations in English or Russian.
2. Select a player from the suggestions to find matches under their previous names too. Open **Date and result** to choose a date range and whose wins or losses to find. Both dates are included.
3. Click the play icon in a row or choose **Watch**. If the game is closed, the hub starts it through Steam. In the online menu, **Leave and watch** exits online mode before playback.

A diamond marks your side. The winner appears in gold. Local matches show Player 1 and Player 2 or Bot. Search for these matches by fighter or date.

If a result is missing, watch the replay to the end. When MKX confirms the result, the hub fills in the missing score or corrects a wrong one in your library. The previous file goes into `backups`. An early exit or a desync leaves the file unchanged. If MKX confirms a **Quitality**, you'll see that label in place of round scores. The win or loss counts toward your stats and the set score.

### Queue and favorites

- Bars mark the replay you're watching. Choose another match during playback to queue it. It gets the number **1** and starts when you leave the current replay for the menu. The queue holds one match.
- **Cancel next replay** clears the queue. Closing the notification only hides it. You can still cancel at the bottom of Match History.
- Click the star or press **Space** to mark a match as a favorite. Clearing the star removes it from all copies. Right-click a row for more actions.

### Sets

A set groups consecutive matches between the same two players with distinct Steam IDs. Switching fighters or sides keeps the set together. A different opponent, a change between known modes or a break of 15 minutes or more starts a new set.

**FT5** means the winner won 5 matches. A 5–4 set has 9 matches. You'll see “Set” instead of FT for a tie or an incomplete result.

Open a set to pick a match. Select a player's name at the top to see which fighters they used. The arrows move one match at a time. If a search finds 2 of 9 matches, the set still shows the overall score. Choose **All matches** to see the rest. Turn off **Show sets** to give each match its own row.

## Profile

When you first launch MKX with the hub connected, the game confirms your Steam account. Select the portrait at the top to open or switch profiles. Even when you're browsing a different profile, new matches belong to the account running the game.

The **Game** tab shows up to 10 recent online results, newest on the left. Your score comes first in this strip. Hover over a result to see the opponent or click to open the match.

| Source | What counts |
| --- | --- |
| MKX stats | Online and offline matches from your game save. Steam leaderboards are listed separately |
| Launcher stats | Your online matches tracked by the hub from start to finish. Importing someone else's replay or deleting a file leaves these results unchanged |

The hub keeps the two sources separate. For your profile portrait, it compares lifetime online matches per fighter and takes the higher count from the two sources. Win rate includes only matches with a winner. For example, 3 wins, 1 loss and 1 match with no result give you a 75% win rate.

### Explore your results

- **Overview.** Choose a period. Select a chart point or win streak to see the matches behind it. Fight time includes only matches with a known duration.
- **Fighters and Opponents.** Click a column heading to sort. Pick a fighter to compare variations, or an opponent to see how you played against them.
- **Matchups.** Select the crossed swords beside a fighter or opponent. Combine fighters, variations and an opponent's name in any order. The 10 latest matches appear below the summary. **Show all matches** opens the full selection.
- **Matrix.** Rows show your fighters and columns show opposing fighters. Each cell shows your win rate, wins and losses. Colors appear from 30 decided matches per pair. Select a cell to narrow results by variation. Page through columns with **PgUp/PgDn** or **LB/RB** on a controller.
- **Sets.** The date of the last match determines which period a set belongs to. Open any of the 10 latest sets or choose **Show all sets** to browse the full history.

In Match History, choose **Summary** to see your profile results with the current filters. If only two matches in a set match your filters, only those two count.

## Files

| Task | What to do |
| --- | --- |
| Watch a recording someone sent you | Drop one file onto the window or select **Open file…**. You can open `.mkxr` files and original MKX recordings, even without an extension. Choose **Save recording** to keep a copy |
| Add recent matches | In **Settings → Match History**, select **Import from Steam**. The hub copies available recordings from all local accounts. It leaves the originals in place and skips duplicates |
| Share a replay | Select **Show in folder** and send the selected file. It may contain player names, Steam IDs and favorite status |
| Delete a file | Click the trash icon or press **Delete**. Check the filename before confirming. The hub moves the selected copy to `deleted` and keeps the match in your history |
| Restore a recording | Clear **Recorded only** and **Favorites**. Select the circular arrow on the match row. If it's unavailable, check `deleted` in your previous recordings folder |
| Refresh the list | If you copied files by hand, choose **Settings → Match History → List refresh… → Refresh list** |

Under **Settings → Match History**, you can enable double-click opening for `.mkxr` or change the recordings folder. To move recordings, allow space for a full copy. Trash and backups stay in the previous folder.

Open **Start → MKX Hub**. To find the files, enter `%LOCALAPPDATA%\MKX Hub` in the address bar in File Explorer.

| Folder | Contents |
| --- | --- |
| `app` | Application, game integration files and uninstaller |
| `data` | Settings, logs and the `records` folder for history and replays |
| `plugin` | Active game module after you connect the game |

On first launch, choose **Copy** to bring over your previous library. The originals stay in place. A separate recordings folder stays in use. For a backup, exit the hub from the system tray and copy the entire `data` folder and any separate replay folder. To uninstall, exit the hub from the system tray and close MKX. Choose **Windows Settings → Apps → Installed apps → MKX Hub → Uninstall** or run `%LOCALAPPDATA%\MKX Hub\app\Uninstall.exe`. Your library stays in place.

The two ZIPs in beta.3 allow beta.2 to upgrade automatically. No manual ZIP download is needed. Enable **Settings → Application → Beta releases** and select **Check now**. Starting with beta.4, the hub uses the installer, verifies the signed checksums and checks the files. Installation waits until MKX is closed.

If you skipped beta.3 and your older installation cannot update, close MKX and exit the hub. Uninstall the old app in Windows Settings and install the new version from a verified Setup.exe. Uninstalling keeps the library and settings. Do not remove the data folder manually.

For isolated tests, extract the app ZIP to an empty writable folder. Before launching it, create an empty `MKX-Hub.test` file next to the EXE. This copy keeps its data in that folder. The game itself is still shared, so close both the game and the hub before switching copies.

**Your online match history won’t carry over if you reinstall Windows or move the hub to another PC.** Keep the `.mkxr` files for replays you want to watch on another PC.

## Settings

### Game integration

Close MKX. Under **Settings → Game → Set up**, choose **Install** or **Connect**. The hub uses the bundled Ultimate ASI Loader. It creates `dinput8.ini` in the game's `Binaries\Retail` folder to point to the hub's game module and installs `dinput8.dll` if needed. You can install the loader offline.

**MKX Frame Lab 1.0.** Install the mod separately. If the hub recognizes it as your only ASI mod, choose **Continue** to connect for the first time. The hub leaves the mod in place and installs its verified loader if needed. The connection stays in place. The game stays closed until you select **Play** or **Watch** and choose a mode for this session.

Launching directly from Steam loads Frame Lab even when the hub is closed. Hub features are inactive in that case. For online play, launch MKX from the hub without Frame Lab.

To see frame data, start MKX from the hub with Frame Lab. Open a replay from the hub’s match history or the game’s recent matches. With the standard mod, the side panels appear after its first measurements.

- **With Frame Lab** for practice and replays. With the standard mod, the hub displays measurements from its log. If F5, F6 or F8 trigger two actions, reassign them in the hub. A compatible experimental core supports the mod’s panel, hitboxes and player selection with F10. Hold Shift for experimental core shortcuts that overlap with hub keys. Press F1 to see the current shortcuts.
- **Without Frame Lab** for online play. Close MKX, leave the hub open, select Play and choose this mode. The hub temporarily moves `MKXFrameLab.asi` and restores it when you quit the game. Your mod settings stay in place.

Entering the online menu does not unload the mod. Launching directly from Steam skips the prompt.

**If you have ASI mods but no loader**, close MKX and check the file list. Select **Connect for this session** to temporarily disable the mods and install the included loader. The hub removes the temporary loader and restores the mods when MKX closes. If you skip the game, exit the hub from the system tray. Selecting **Exit** in the confirmation window leaves your files untouched. The hub and game must be on the same drive.

If a verified loader is already installed, check the mod list. **Continue without mods** temporarily moves the listed ASI files to `backups/mods` next to the hub. The game and hub must be on the same drive. Mods return when you close the game. If you never started the game, exit the hub from the system tray. After a crash, reopen the hub from the same folder. Wait for mods to return before moving the hub.

If you use the ZIP version, close MKX, select **Disconnect** and turn off automatic startup before deleting its folder. To remove an installed copy, use Windows Settings.

### Window and game

- In **Settings → Game**, choose your MKX folder or disable **60 FPS in menus and cinematics**. The change applies the next time MKX starts and only affects in-engine scenes.
- In **Settings → Application**, choose the language, startup behavior and interface animations. Starting the hub with Windows leaves the game closed. Click the X icon near the clock to reopen the window. To quit, right-click the icon and select **Exit**.
- **Home background lighting** is off by default. When enabled, the background brightens on hover or focus. With animations off, it stays bright. Lighting requires hardware acceleration. Restart the hub after changing acceleration.
- If you turn off **In-game overlay**, the shortcut opens the hub window over a windowed or borderless game. Exclusive fullscreen requires the in-game panel.

### Updates

**To get future betas, opt in to beta updates.** Even if you installed the first beta, `1.0.0-beta.1`, the hub checks for stable releases only by default.

1. Open **Settings → Application**.
2. Choose **Automatic** or **Notify only** and enable **Beta releases**.
3. To check for updates right away, close the game and select **Check now**. **Do not check** also disables manual checks.

In automatic mode the hub verifies the signature and checksum of the download. It installs updates before starting MKX or when the hub restarts. To update manually, close MKX and exit the hub from the system tray. Replace `MKX-Hub.exe` and `MKX-Hub.asi` together. Keep your recordings folder and `settings.json`.

## Troubleshooting

- **Game not found.** In **Settings → Game → Game folder…**, select your MKX folder or `Binaries\Retail`. If the hub doesn't support the installed version, verify game files in Steam.
- **Replay won't start.** Check game integration and make sure the file is in the selected folder. If playback goes out of sync, compare it with the same recording in MKX's own replay menu.
- **The hub can't read settings.** Exit from the tray, restore `settings.json` from a backup or update the hub.
- **Bug or suggestion.** Go to **About → Report a bug** or **Suggest an improvement**. **Settings → Application** lets you view the report or open the logs folder. Check file and folder names before sharing anything. The optional `.dmp` diagnostic file may contain private information. It's off by default and excluded from the report ZIP.
