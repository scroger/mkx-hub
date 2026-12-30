# Packaging a mod for MKX Hub with `mkxmod.json`

[Kit overview](README.md) · [Русский](MOD-FORMAT.ru.md)

A version 1 `mkxmod.json` manifest describes one package. It tells MKX Hub which files to install together, where they go and which other packages they need. The player gets one library entry and can disable the whole package in one step.

The manifest is optional. The hub still recognizes supported ZIPs, folders and individual files without it. **When the selected ZIP or folder contains `mkxmod.json`, only the files listed in it belong to the package.** The hub won't automatically add neighboring files. An invalid manifest or a second manifest stops the import.

In the hub, open **Mods → For mod authors → Save examples…**. The `MKX-Hub-ModKit` folder contains the guides and eight templates.

On a new import without a manifest, the hub writes `mkxmod.json` beside its library copy with online play set to `untested`. Copy the manifest and `files` to a separate working folder before editing. Include the manifest and your own files in the release ZIP. Leave out the hub’s private records. Editing a library manifest does not change an approved installation.

## Pick a template

Copy **one** folder from `examples` and supply your own files at the paths listed in `source`. The templates contain manifests only. If you change filenames or destinations, update the paths, actions and hashes. Replace the sample IDs across all related packages. Zip each package separately.

| Template | When to use it |
| --- | --- |
| [Add](examples/add/mkxmod.json) | Install a single ASI at an unused path. |
| [Replace](examples/replace/mkxmod.json) | Replace one stock costume. The example includes the original file's hash. |
| [Patch](examples/patch/mkxmod.json) | Modify the same costume using an `.xdelta` patch. Choose either the replacement or the patch. |
| [Plugin with settings](examples/plugin/mkxmod.json) | Install an ASI, its INI and a companion core. Remove unused entries from `files`. |
| [Dependency and conflict](examples/dependencies/mkxmod.json) | Add a resource that requires `studio.base` from the replacement template. It conflicts with `studio.blue` from the plugin template. |
| [Composite package](examples/composite/mkxmod.json) | Replace a resource and a game script together. |
| [New slot](examples/new-slot/mkxmod.json) | Describe four related files for a new costume. The template shows the minimum set for import. |
| [Visual effect](examples/effect/mkxmod.json) | Add a configuration and a shader. Installation requires a compatible runtime from the library. |

## Try an import without game data

1. Create an empty `Demo` folder outside the game directory.
2. Save the seven letters `example` in a file named `example.xxx`, without quotes or a trailing newline. **This placeholder is for testing the library only. Do not install it in the game.**
3. Save the following as `mkxmod.json` in the same folder using UTF-8.

```json
{
  "format": 1,
  "id": "demo.costume",
  "name": "A test package",
  "version": "1.0",
  "online": "untested",
  "files": [
    {
      "source": "example.xxx",
      "target": "Asset/CHAR_Sonya_A.xxx",
      "action": "replace"
    }
  ]
}
```

Close MKX and select **Mods → Add…**. Choose a ZIP containing both files or open `Demo` and click **Select current folder**. You can also select `mkxmod.json` itself to read its folder. Check that the import preview shows **A test package 1.0** and `Asset/CHAR_Sonya_A.xxx`. Select **Add**. One entry should appear in the library. Import leaves the game files untouched.

For your release, replace the placeholder with your own compatible resource and set your own `id`, `name` and `version`. Change `target` if you are replacing a different costume. Import checks the package contents. Installation also checks the original game file and the structure of the replacement `.xxx`.

## Manifest fields

`mkxmod.json` can be up to 256 KiB. Use UTF-8 with or without a BOM. Write standard JSON without comments or extra fields. The first five fields in this table are required.

| Field | Value |
| --- | --- |
| `format` | The number `1`. |
| `id` | A stable package identifier, 1–64 characters. Start with a lowercase ASCII letter or digit. The remaining characters can also include `.`, `-` and `_`. |
| `name` | A nonempty display name, up to 192 UTF-8 bytes. Unicode names are supported. |
| `version` | A string of up to 48 UTF-8 bytes, displayed after the name. An empty string `""` is allowed. |
| `author` | Author name, nickname or team. One line of up to 192 UTF-8 bytes. |
| `description` | Plain text for the mod details window, up to 4,096 UTF-8 bytes. Use `\n` for a line break and `\n\n` for a new paragraph. |
| `homepage` | Mod homepage, for example the mod description on Nexus Mods. |
| `download` | Link to the files page or the archive itself. |
| `files` | An array of 1–1,024 entries, one per destination file. |
| `requires` | Optional array of package IDs that must be installed first. |
| `conflicts` | Optional array of incompatible package IDs. |
| `online` | Author’s assessment of online play. Defaults to untested when omitted. |
| `requires_runtime` | Optional list of components. Allowed values are `asi_loader` and `3dmigoto`. |
| `compatibility_note` | Optional one-line author note of up to 1,024 UTF-8 bytes. |

### Author, description and links

All four fields are optional. Place them next to `name` at the top level of `mkxmod.json`. Replace the sample values below or omit any fields you do not need.

```json
{
  "author": "Northern Studio",
  "description": "Changes the training arena lighting.\n\nKeeps the original music.",
  "homepage": "https://example.org/mods/blue",
  "download": "https://example.org/mods/blue/files"
}
```

Use `description` to explain what the mod changes. This text appears in mod details. Put installation requirements in `compatibility_note` so players see them before installing. Addresses in the description are plain text.

The author appears during import and in mod details. Select the mod name in either table to see the links and their destination domains. Links open in the default browser only when selected. The hub never downloads or installs a file from these links.

Use public HTTPS website addresses of up to 2,048 bytes each. Omit credentials, private links, spaces and local file paths. Changing only the author, description or links on an otherwise identical package will neither duplicate it nor overwrite the saved information. Update `version` for a new release.

### Dependencies and special requirements

- Use `requires` for mod IDs. For example, `"requires": ["mkxhook"]` requires MKXHook to be installed. The `mkxhook-60` edition is a separate mod. The hub checks the plugin files for these editions. A matching name is insufficient.
- Use `requires_runtime` for components. For example, `"requires_runtime": ["asi_loader"]` requires a recognized ASI loader in the game folder. Do not list DLL paths or include a loader with every package.
- For shader effects, use `"requires_runtime": ["asi_loader", "3dmigoto"]`. Include `ShaderFixes` and `d3dx.ini`. The hub looks for a runtime in the package or a library package with identical `d3dx.ini` contents. Missing or ambiguous runtimes block installation.
- Use `compatibility_note` for requirements the hub cannot verify. For example, `"compatibility_note": "This version requires a separate MKXHook preset. See the author’s guide."` The hub shows this text before installation and launch. It does not execute commands, open links or change another mod’s settings.

The hub infers ASI loader and shader requirements even when `requires_runtime` is absent. You can import a mod with missing dependencies into the library. Obtain the required components from a trusted source before installation. The hub does not search for or download DLLs.

### Online play

| Field value | Meaning |
| --- | --- |
| `tested` | The author tested online play with this version of the mod and it worked. |
| `untested` | Online play was not tested or no information is available. |
| `not_recommended` | The author recommends disabling the mod before playing online. |
| `incompatible` | According to the author, online play does not work with this mod. |

Templates use `untested`. Keep that value if you are unsure. The hub shows this assessment during import, in the package details and before launch. It does not guarantee compatibility with other mods. The general online warning stays in place for all four values.

### Each entry in `files`

Three fields are required. `source` is relative to the manifest's folder, `target` is relative to the MKX directory and `action` selects an operation below. For example, if the ZIP contains `Demo/mkxmod.json` and `Demo/data/blue.xxx`, set `source` to `data/blue.xxx`.

| `action` | What happens |
| --- | --- |
| `add` | Adds a file at an allowed, unused path. A stock MKX file cannot be declared new, even if it is missing on disk. |
| `replace` | Replaces a complete stock file. The hub verifies and backs up the original first. |
| `patch` | Applies an `.xdelta` patch to a verified stock `.xxx` file. The target remains `.xxx`. The patch can be up to 32 MiB. The original and result can each be up to 256 MiB. |

Three optional fields accept SHA-256 digests. Each value is a string of 64 lowercase hexadecimal characters (`0–9`, `a–f`).

| Field | File to hash |
| --- | --- |
| `sha256` | The `source` file before packaging. For `patch`, hash the patch itself. |
| `original_sha256` | The unmodified MKX file for `replace` or `patch`. The digest must match the hub's reference for the target path. |
| `result_sha256` | The complete file produced by the patch. Only valid for `patch`. |

To get a digest, open PowerShell in the file's folder and run this command. Convert the letters to lowercase before pasting the value into JSON.

```powershell
(Get-FileHash .\example.xxx -Algorithm SHA256).Hash
```

The hub calculates hashes for the input files and checks them again during import. If you change a file after reviewing the list, reopen the package.

## Paths and supported files

Use relative paths with `/` and ASCII characters. Keep the folder capitalization shown below. Avoid drive letters, `..`, empty components, reserved Windows names, links and names ending in spaces or periods. A path can contain up to 512 characters, with up to 255 per component.

Keep the file extension when adding or replacing a file. For resource, script and ASI names before the extension, use up to 96 ASCII letters, digits, spaces, hyphens and underscores. Under `Binaries/Retail/`, match the folder capitalization in the table and use lowercase target extensions. Targets must be unique regardless of case. Publish alternatives for the same costume in separate ZIPs.

| Destination | Supported files |
| --- | --- |
| `Asset/` | Stock `.xxx` files starting with `CHAR_`, `BGND_`, `UI_`, `SND_` or `DISM_`, and `CHAR_*.tfc` textures. |
| `MKScript/` | Stock `CHAR_*` and `TRAIT_*` files ending in `.mko`, `.module` or `.tweak`. |
| `Binaries/Retail/` | Use `add` for `Example.asi` and its optional `Example.ini` and `Example_core.dll`. Preserve the filenames and list each file explicitly. Plugins need a recognized loader. |
| `Binaries/Retail/ShaderFixes/` | Flat `.txt`, `.bin`, `.hlsl` and `.ini` files. Include `Binaries/Retail/d3dx.ini` in the same package. An effect without its own runtime needs a single compatible runtime in the library with the same configuration file. |

A **new costume slot** needs at least `Asset/CHAR_X.xxx`, `Asset/CHAR_X.tfc`, `Asset/CHAR_X_ScriptAssets.xxx` and `MKScript/CHAR_X.mko`. Substitute the same slot identifier for `X` in all four names. Use `add` for new files. Only a new slot package can replace stock `Config/Coalesced.ini` and `Localization/Coalesced.*` files. Keep their original filenames.

Use a regular ZIP without a password or archive comment, up to 384 MiB on disk and 512 MiB unpacked. For larger packages, select an unpacked folder of up to 2 GiB. Input can contain up to 2,048 files and directories, with up to 12 components per path. Files listed in `files` must be nonempty. The limit per file is 512 MiB, reduced to 64 MiB for ASI and DLL files and 1 MiB for INI files.

## Compatibility and conflicts

Keep the same `id` for updates. Only one version of a given ID can be active at a time. The hub checks for dependencies by ID among active packages. Importing a dependency into the library is only the first step. The hub uses `version` for display and does not download dependencies.

For example, with `"requires": ["studio.base"]`, install `studio.base` first. Disable packages in reverse order. A conflict declared by either package, such as `"conflicts": ["studio.blue"]`, prevents both from running together. The two arrays can contain up to 64 entries combined. Omit the package's own ID. Overlapping target paths also create a conflict, even with both arrays empty.

List the versions of MKX Hub and MKX you tested in your release notes. For older hub versions, prepare and test a separate ZIP without the manifest if the mod can work without its rules. Older versions may not honor `files`, `requires` or `conflicts`.

## Testing and removal

Names, IDs and hashes do not authenticate the author or grant extra write permissions. A manifest cannot run commands. Installers and arbitrary DLLs are unsupported. The game can load plugin code. Only install packages from sources you trust.

1. Keep the original ZIP. Test importing both the folder and the ZIP. Compare the target list with your manifest, including dependencies and alternatives.
2. With MKX closed, use **Install** on a test copy of the game. Test the real mod offline. Check that a conflicting version stays unavailable. **The mod stays installed when you exit the hub.**
3. Close MKX and select **Disable**. Check that added files are gone and that restored files match their original hashes. If a file changed while the mod was active, save a separate copy and investigate the difference before restoring it.
4. Select the **trash icon** on the right of a disabled package and confirm. The hub permanently deletes its own copy. The source folder, ZIP and backups of original files remain intact.
