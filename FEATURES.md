# Using MKX Hub

[Installation](README.md) · [Русский](FEATURES.ru.md)

[Recording](#recording) · [Controls](#controls) · [Match history](#match-history) · [Profile](#profile) · [Files](#files) · [Settings](#settings) · [Troubleshooting](#troubleshooting)

## Recording

By default, open the hub **before launching MKX**. Click **Play** or start the game from Steam. Recording and playback require [game integration](#game-integration).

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

1. If the summary is visible, choose **Filters**. Enter a player name, Steam ID or fighter name. Suggestions appear when you select a field and narrow down as you type. You can search for fighters and variations in English or Russian.
2. Select a player from the suggestions to find matches under their previous names too. The field shows the latest known name while the search uses the Steam ID. Choose **More** to filter by match type, date and result. Both dates are included.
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

Select the **Player 1** column heading to put yourself on the left. Select **Me** beside the diamond to restore the original sides. This preference applies to match history, sets, King of the Hill and Survivor sessions, and profile tables. Other players’ matches retain their original order. Player 1 and Player 2 filters always refer to the original sides.

### King of the Hill and Survivor

In Match History, open **Filters → More** and select **King of the Hill** or **Survivor**. **All online** includes online matches across modes. **Unknown type** finds older matches with no mode or connection information.

With **Show sets** enabled, consecutive matches in either mode form a session for the selected profile. In Survivor, a single round decides the match. Switching opponents or sides keeps the session going. A different mode or a break of at least 15 minutes starts another session. Older recordings cannot distinguish a long wait in the same room from a quick switch to a different room.

The KOTH or SURV badge sits above the score and the match count appears below it. Your wins appear on the left of the score and losses on the right. Player 2 shows the most frequent opponent. Open the session and select **Filters**. Search by opponent name or Steam ID, character or variation, or combine both fields. **Summary** shows the results for these matches. Matches with unknown results do not affect your win rate. The profile counts individual matches but excludes these sessions from head-to-head set statistics.

## Profile

When you first launch MKX with the hub connected, the game confirms your Steam account. Select the portrait at the top to open or switch profiles. Even when you're browsing a different profile, new matches belong to the account running the game.

The **Game** tab shows up to 10 recent online results, newest on the left. Your score comes first in this strip. Hover over a result to see the opponent or click it to focus that match in the table below.

| Source | What counts |
| --- | --- |
| MKX stats | Online and offline matches from your game save. Steam leaderboards are listed separately |
| Launcher stats | Your online matches tracked by the hub from start to finish. Importing someone else's replay or deleting a file leaves these results unchanged |

The hub keeps the two sources separate. For your profile portrait, it compares lifetime online matches per fighter and takes the higher count from the two sources. Win rate includes only matches with a winner. For example, 3 wins, 1 loss and 1 match with no result give you a 75% win rate.

### Explore your results

- **Overview.** Choose a period. Select a chart point or win streak to see the matches behind it. Fight time includes only matches with a known duration.
- **Fighters and Opponents.** Click a column heading to sort. Pick a fighter to compare variations, or an opponent to see how you played against them.
- **Matchups.** Select the crossed swords beside a fighter or opponent. Combine fighters, variations and an opponent's name in any order. Once you make a selection, up to 10 recent matches appear. Switching tabs keeps the matchup filters. Select **Summary** to see your results. **Show all matches** opens the full selection.
- **Matrix.** Rows show your fighters and columns show opposing fighters. Each cell shows your win rate, wins and losses. Colors appear from 30 decided matches per pair. Select a cell to narrow results by variation. Page through columns with **PgUp/PgDn** or **LB/RB** on a controller.
- **Sets.** The date of the last match determines which period a set belongs to. Use **Filters** to search the entire period by opponent name or Steam ID. The table shows up to 10 recent sets. **Show all sets** opens the full filtered history.

Match history opens on **Summary** when profile results are available. Choose **Filters** to change the selection. If only two matches in a set match your filters, only those two count.

## Files

| Task | What to do |
| --- | --- |
| Watch a recording someone sent you | Drop one file onto the window or select **Import file…**. You can open `.mkxr` files and original MKX recordings, even without an extension. Choose **Save recording** to keep a copy |
| Add recordings from a folder | Choose **Import from folder…** and select a folder. The hub checks `.mkxr` and `RecentRecording0`–`RecentRecording9` files in that folder, skips subfolders and leaves the originals in place. Importing again won’t create duplicates |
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
| `mods` | Mod library and backup copies |

**If you extracted a ZIP.** Since beta.2, standard copies under the same Windows account share their data. The installer leaves the extracted copy in place. To keep one copy, exit from the tray, install the hub and open it from Start. Check your history, mods and recordings folder before removing the old folder.

RC3 is the final release with an application ZIP. If you have beta.2, update to RC3 or install the next version manually.

On first launch, choose **Copy** to bring over your previous library. The originals stay in place. A separate recordings folder stays in use. For a backup, exit the hub from the system tray and copy the `data` and `mods` folders along with any separate recordings folder. To uninstall, exit the hub from the system tray and close MKX. Choose **Windows Settings → Apps → Installed apps → MKX Hub → Uninstall** or run `%LOCALAPPDATA%\MKX Hub\app\Uninstall.exe`. Your library stays in place.

You can update directly from beta.2, beta.3, RC1 or RC2 to RC3. Close MKX. Under **Settings → Application**, select **Automatic**, enable **Beta releases** and select **Check now**. The hub verifies the signed checksums, downloads the app ZIP and checks its contents against the expected hash. Restart the hub after the download finishes. **Notify only** shows a link to the release.

For a first installation, download **Setup.exe**. You can skip the ZIP files. Developers use `-symbols.zip` to investigate crashes.

To test a build from source separately, extract the ZIP you built into an empty, writable folder. Before running it, create an empty `MKX-Hub.test` file next to the EXE. This copy keeps its data in that folder. The game is shared, so close both the game and the hub before switching copies.

**Your online match history won’t carry over if you reinstall Windows or move the hub to another PC.** Keep the `.mkxr` files for replays you want to watch on another PC.

## Mods and skins

Close MKX and drop ZIPs, folders or multiple files on **Mods**, or select **Add…**. To import a folder, open it and choose **Select current folder**. Extract RAR archives first. Drop `.mkxr` replays separately.

If the hub cannot find MKX, install the game in Steam or select **Game settings** and choose the folder. Once the folder is found you can manage mods without signing in to Steam. For recording and the overlay, select **Set up** in the MKX Hub row.

The hub skips verified duplicates. Different versions with distinct files or installation rules stay separate. The package details and launch prompt show the author’s assessment of online play. Without an assessment, the hub shows that online play is untested.

1. Review the components and destinations. Adding a package stores a copy in the library and leaves the game unchanged.
2. Select **Install**. Plugins need an ASI loader. If another package already uses the same file, disable that package first. Only install code you trust.
3. Select **Play** or **Watch**. The hub lists the active mods. Disable third-party mods before playing online.
4. Mods stay installed after you exit the hub. They may also load when you launch MKX from Steam. Recording and the hub overlay need the hub running.
5. Close the game. Select **Disable** on a package or **Disable mods** for all mods installed by the hub. Disable manual installations individually. The trash icon on the right permanently deletes a disabled library copy after confirmation.

**If you changed files by hand**, open **Mods**. The **Installed** table is above the **Library** table. Scroll each table independently. Installing a mod moves it to Installed. Disabling it puts it back in the library. The hub adds recognized mods to the library. If you removed all the mod files and restored the originals, your library copy stays available. It will only be installed again if you choose to install it.

If some files are missing or you replaced them with a different version, select **Review changes**. Check the list before confirming. The hub keeps files from the other version. For a missing game resource, the hub can restore a verified backup. If the original is missing, provide your own copy or restore the game through Steam.

Deleting the library copy by hand leaves an installed mod in the game. With the installation record and backups intact, use **Review changes** to disable the mod and restore the originals. You will need the mod files to reinstall it. Keep the `mods` folder, including its installation records and backups.

**Rescan game** updates the mod list and checks for missing game files. It compares file sizes and checks the contents of selected files. Your game files stay unchanged. If anything needs attention, the hub suggests a next step. **Rebuild list** restores the list from saved copies.

**Incomplete** means part of the library copy is missing. For a disabled mod, use the trash icon and add the mod again. If the hub finds a complete manual installation of that version, it can save the missing files before disabling it. If the files have changed, select the mod name and keep your own copy separately before adding it again.

When you add a mod without a manifest, the hub creates `mkxmod.json` in its library. The default online status is untested. Review any author requirements before installation and launch. The hub leaves third-party settings unchanged.

The hub uses information from your Steam installation and falls back to its own file list. Before replacing a file, it checks that the original can be restored. You can add a mod before its dependencies are available and install it once they are ready.

Both tables group items under **Mods**, **Skins**, **Arenas**, **Effects**, **Interface**, **Sounds** and **Music**. Empty groups stay hidden. Select a group heading to collapse or expand it. The hub remembers your choice separately for each table until you exit the app. A costume and its separately installable effects each have their own row.

Select a mod name in either table to view details. The author, description and links appear when provided. **Mod page** and **Download** open in your browser. Check the displayed website before following a link.

**Two skins with the same name?** Close MKX. Select a mod name in the table, choose **Rename**, enter a new name and select **Save**. Clear the field and save to restore the original name. This works for mods the hub recognized automatically. The mod files stay unchanged.

Choose **For mod authors → Save examples…** to get offline guides and eight templates.

See the [mkxmod.json author guide and examples](mod-kit/MOD-FORMAT.md). They are packaged separately as `MKX-Hub-vVERSION-ModKit.zip`. Regular ZIPs, files and folders work without a manifest.

## Settings

### Game integration

Close MKX. Under **Settings → Game → Set up**, choose **Install** or **Connect**. The hub uses the bundled Ultimate ASI Loader. It creates `dinput8.ini` in the game's `Binaries\Retail` folder to point to the hub's game module and installs `dinput8.dll` if needed. You can install the loader offline.

**Start the hub with MKX.** Set up game integration first. Enable this option under **Settings → Game** to open the hub in the system tray when you start MKX from Steam. Wait for the connection before starting a match. If the hub is already running, a second window won’t open. The hub stays in the tray when you exit MKX.

This option applies to the selected copy on a local drive. Run Steam, MKX and the hub without administrator privileges. If you move the hub or replace its files, turn the option off and on again. With third-party mods installed, open the hub first and check the list under **Mods**.

### WB relay

If you cannot sign in or join rooms, close MKX. In **Settings → Game**, set up game integration, choose a server and turn on **Use a relay for WB services**. Start MKX from the hub. Overlay settings show the selected route.

The relay is off by default. Choose **MKX Hub server** or enter your own address. To enter an address, choose **Custom IP**, enter a public IPv4 address without a port and select **Save**. The hub remembers the address after restarting, even if you turn the relay off. The overlay shows the hub server address or **Custom IP**.

Use only a relay you trust. Its operator can see your IP address, connection times and traffic volume. Matches use Steam. Requests made by Steam itself are outside the relay’s scope.

The setting applies only when the game runs with the hub plugin. To restore normal connections, close MKX and turn the switch off. The hub leaves the hosts file untouched. Any manual entries still apply.

### MKX Frame Lab

Frame Lab is a separate download. Close MKX, open **Mods** and install one version of Frame Lab. Select **Play** or **Watch**. The hub lists the mods that will load. Your selection stays in place for the next launch.

**Before playing online**, close MKX, select **Disable** next to Frame Lab and restart the game. Entering the online menu keeps the mod active. Launching from Steam can load it even when the hub is closed.

**Original Frame Lab 1.0.** Start MKX from the hub with the mod installed. Open a replay from the hub’s match history or the game’s recent matches. The side panels appear after the mod takes its first measurements.

Hold **Shift** and use the top number row. **1–3** control speed, **4** pauses or resumes a replay and **5** advances one frame while paused. **6–8** switch frame data modes and **9** toggles the background. Speed and frame data controls are also available in practice. If you changed the mod’s keys, check the shortcuts in Settings or Help (**F1**).

**Replay edition.** A compatible core supports the mod’s panel, hitboxes and player selection with **F10**. If the hub already uses a key, hold **Shift** for the mod command.

### Disconnecting the hub

If you use the ZIP version, close MKX, select **Disconnect** and turn off automatic startup before deleting its folder. To remove an installed copy, use Windows Settings.

### Window and game

- In **Settings → Game**, choose your MKX folder or disable **60 FPS in menus and cinematics**. The change applies the next time MKX starts and only affects in-engine scenes.
- In **Settings → Application**, choose the language, startup behavior and interface animations. Starting the hub with Windows leaves the game closed. Click the X icon near the clock to reopen the window. To quit, right-click the icon and select **Exit**.
- **Home background lighting** is off by default. When enabled, the background brightens on hover or focus. With animations off, it stays bright. Lighting requires hardware acceleration. Restart the hub after changing acceleration.
- The hub builds the **About** background from your installed MKX files. Play Predator against Alien online, on either side, with the hub open to unlock a chance of seeing their duel. The chance starts at 5% and reaches 25% after nine matches. The hub counts the selected profile’s entire personal match history, even without saved replays.
- If you turn off **In-game overlay**, the shortcut opens the hub window over a windowed or borderless game. Exclusive fullscreen requires the in-game panel.

### Updates

Automatic installation requires a writable folder on a local drive. In a network folder you can receive notifications and install updates manually.

**To get future betas, opt in to beta updates.** Even if you installed the first beta, `1.0.0-beta.1`, the hub checks for stable releases only by default.

1. Open **Settings → Application**.
2. Choose **Automatic** or **Notify only** and enable **Beta releases**.
3. To check for updates right away, close the game and select **Check now**. **Do not check** also disables manual checks.

Starting with RC3, the hub checks at startup and once a day while it stays open. It also checks when you enable updates or change the release channel. Downloads wait until you exit MKX.

Automatic mode verifies the signature and checksum of the download. The update installs before MKX starts or when the hub restarts. To update manually, close MKX and exit the hub from the system tray. Uninstall the previous version in Windows Settings, then run the verified installer for the new version. Your history, replays and settings stay in place.

## Troubleshooting

- **Game not found.** In **Settings → Game → Game folder…**, select your MKX folder or `Binaries\Retail`. If the hub doesn't support the installed version, verify game files in Steam.
- **Replay won't start.** Check game integration and make sure the file is in the selected folder. If playback goes out of sync, compare it with the same recording in MKX's own replay menu.
- **The hub can't read settings.** Exit from the tray, restore `settings.json` from a backup or update the hub.
- **Bug or suggestion.** Go to **About → Report a bug** or **Suggest an improvement**. **Settings → Application** lets you view the report or open the logs folder. Check file and folder names before sharing anything. The optional `.dmp` diagnostic file may contain private information. It's off by default and excluded from the report ZIP.
