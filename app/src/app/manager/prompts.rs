use super::*;

pub(super) fn explain(e: &io::Error) -> &'static str {
    if let Some(code) = engine::custom::asset_error(e) {
        return match code {
            "no-plugin" => tr!(
                "Выберите ASI вместе с его настройками и ядром. Отдельная DLL или INI не определяет мод.",
                "Select the ASI together with its settings and core. A DLL or INI on its own does not identify a mod."
            ),
            "asset-original" => tr!(
                "Это оригинальный файл MKX. Чтобы вернуть его в игру, выберите «Указать оригинал…» в строке замены.",
                "This is an original MKX file. Choose Select original on the replacement row to restore it."
            ),
            "rar-volumes" => tr!(
                "Распакуйте RAR в одну папку. Нажмите «Добавить…», откройте папку и нажмите «Выбрать текущую папку».",
                "Extract all RAR volumes to one folder. Choose Add…, open the folder and click Select current folder."
            ),
            "asset-scripts" => tr!(
                "В пакете есть скрипты или новый слот костюма. Этот набор нельзя установить как обычный скин.",
                "This package includes scripts or a new costume slot. It cannot be installed as a regular skin."
            ),
            "custom-dll" => tr!(
                "Не удалось определить назначение DLL. Выберите комплект с поддерживаемым плагином или эффектом.",
                "Unrecognized DLL. Choose a package with a supported plugin or effect."
            ),
            "custom-variants" => tr!(
                "Несколько файлов меняют один костюм. Импортируйте варианты по одному.",
                "Several files replace one costume. Import one variant at a time."
            ),
            "asset-header" => tr!(
                "Заголовок файла не соответствует формату MKX.",
                "The file header does not match the MKX format."
            ),
            _ => tr!(
                "Не удалось проверить структуру файла. Игра не изменена.",
                "Could not verify the file structure. Game files unchanged."
            ),
        };
    }
    match e.to_string().as_str() {
        "frame-ini-missing" => tr!(
            "Нет штатного MKXFrameLab.ini. Добавьте полный ZIP с ASI, ядром и настройками.",
            "The original MKXFrameLab.ini is missing. Import a complete ZIP with the ASI, core and settings."
        ),
        "different-baseline" => tr!(
            "Файл соответствует другой версии игры. Хаб не может безопасно заменить его в этой сборке.",
            "This file belongs to a different game version. It cannot be safely replaced in this build."
        ),
        "different-import" => tr!(
            "Файлы или библиотека изменились. Проверьте комплект и добавьте его заново.",
            "The files or library changed. Review the package and add it again."
        ),
        "different-set" => tr!(
            "Набор модов изменился. Проверьте его и повторите запуск.",
            "Mods changed. Review the selection and try launching again."
        ),
        "delete-changed" => tr!(
            "Пока окно было открыто, набор изменился. Проверьте папку игры и выберите мод заново.",
            "The mod selection changed. Rescan the game and select the mod again."
        ),
        "package-extra-files" => tr!(
            "В папке мода есть другие файлы. Перенесите их в отдельную папку и повторите удаление.",
            "Move the extra files out of the mod folder, then try deleting it again."
        ),
        "bad-mod-description" => tr!(
            "Проверьте поле description в mkxmod.json. Введите описание до 4096 байт или удалите поле.",
            "Check description in mkxmod.json. Enter up to 4,096 bytes of text or remove the field."
        ),
        "mod-name-save" => tr!(
            "Не удалось сохранить название. Проверьте доступ к библиотеке модов и повторите попытку.",
            "Could not save the name. Check access to the mod library and try again."
        ),
        "bad-mod-author" => tr!(
            "Проверьте поле author в mkxmod.json. Имя автора должно занимать одну строку до 192 байт.",
            "Check author in mkxmod.json. Use a single line of up to 192 bytes."
        ),
        "bad-mod-link" => tr!(
            "Проверьте ссылки в mkxmod.json. Укажите адрес сайта с https:// без пробелов, логина и пароля.",
            "Check the links in mkxmod.json. Use an https:// website address without spaces, usernames or passwords."
        ),
        "bad-package-manifest" => tr!(
            "Проверьте версию mkxmod.json, пути и контрольные суммы пакета.",
            "Check the mkxmod.json version, file paths and digests."
        ),
        "duplicate-target" => tr!(
            "В комплекте разные файлы для одного места. Добавьте варианты отдельно.",
            "Different files target the same location. Import the variants separately."
        ),
        "shader-runtime" => tr!(
            "Сначала добавьте подходящий модуль шейдеров в библиотеку.",
            "Add a compatible shader runtime to the library first."
        ),
        "dependent-active" => tr!(
            "Сначала отключите моды, которым нужен этот комплект.",
            "Disable packages that require this one first."
        ),
        "saved-set-changed" => tr!(
            "Сохранённый набор изменился. Проверьте файлы в разделе «Моды».",
            "The saved selection has changed. Check the files under Mods."
        ),
        "original-needed" => tr!(
            "Не найден проверенный оригинал. Нажмите «Указать оригинал…» и выберите сохранённый файл.",
            "No verified original found. Choose Select original and locate a saved copy."
        ),
        "original-backup-changed" => tr!(
            "Сохранённая копия оригинала повреждена. Хаб оставил её на месте. Восстановите файлы игры через Steam и проверьте папку в хабе.",
            "The saved original is damaged. The hub kept it intact. Verify game files in Steam, then rescan in the hub."
        ),
        "wrong-original" => tr!(
            "Содержимое не совпало с оригиналом для этой версии MKX. Выберите другую копию. Игра не изменена.",
            "The file does not match the original for this version of MKX. Choose another copy. Game files unchanged."
        ),
        "loader" => tr!(
            "Для запуска с модами выберите «Настроить связь» во вкладке «Моды».",
            "To launch with mods, select Set up on the Mods tab."
        ),
        "legacy" => tr!(
            "Для связи с хабом выберите «Заменить» рядом со сторонним загрузчиком.",
            "To connect the hub, select Replace next to the third-party loader."
        ),
        "detach-first" => tr!(
            "Сначала отключите связь с игрой в настройках. Затем верните прежний загрузчик.",
            "First disconnect the game in Settings, then restore the previous loader."
        ),
        _ => super::reason(e),
    }
}

pub(super) fn online(status: engine::OnlineStatus) -> &'static str {
    match status {
        engine::OnlineStatus::Tested => tr!(
            "По данным автора, игра по сети работает.",
            "Online play works according to the author."
        ),
        engine::OnlineStatus::Untested => {
            tr!("Игра по сети не проверена.", "Online play is untested.")
        }
        engine::OnlineStatus::NotRecommended => tr!(
            "Автор не рекомендует играть по сети.",
            "The author advises against online play."
        ),
        engine::OnlineStatus::Incompatible => tr!(
            "По данным автора, игра по сети не работает.",
            "Online play does not work according to the author."
        ),
    }
}

pub(super) fn note(p: &Package) -> Option<String> {
    if p.compatibility_note.is_empty() {
        return None;
    }
    let note = &p.compatibility_note;
    Some(tr!(
        format,
        "Условия автора — {note}",
        "Author’s requirements — {note}"
    ))
}

fn links(p: &Package) -> ModelRc<crate::ui::ModLink> {
    let links: Vec<_> = [
        (tr!("Страница мода", "Mod page"), &p.attribution.homepage),
        (tr!("Скачать", "Download"), &p.attribution.download),
    ]
    .into_iter()
    .filter_map(|(name, address)| {
        let url = engine::package::web_link(address)?;
        let host = url.domain()?;
        // The URL parser outputs an ASCII domain. Keep its right end in
        // view even when a publisher uses very long subdomains.
        let mut site = if host.len() > 28 {
            format!("…{}", &host[host.len() - 27..])
        } else {
            host.to_owned()
        };
        if let Some(port) = url.port() {
            site.push_str(&format!(":{port}"));
        }
        Some(crate::ui::ModLink {
            caption: format!("{name} · {site}").into(),
            url: address.as_str().into(),
        })
    })
    .collect();
    ModelRc::new(VecModel::from(links))
}

fn describe(p: &Package, details_requested: bool) -> String {
    let mut details = vec![display_name(p).to_owned()];
    if details_requested && let engine::names::Naming::Local(_) = &p.naming {
        details.push(tr!(
            format,
            "Исходное название — {}",
            "Original name — {}",
            p.name
        ));
    }
    let author = &p.attribution.author;
    if !author.is_empty() {
        details.push(tr!(format, "Автор — {author}", "By {author}"));
    }
    if details_requested {
        let description = p.attribution.description.trim();
        if !description.is_empty() {
            details.push(tr!(
                format,
                "\nОписание автора\n{description}\n",
                "\nAuthor’s description\n{description}\n"
            ));
        }
        details.push(format!(
            "{} · {}",
            group_title(p.category()),
            method_title(p)
        ));
    }
    if p.kind != Kind::Loader {
        details.push(online(p.online).to_owned());
        if let Some(note) = note(p) {
            details.push(note);
        }
        if !p.requires.is_empty() {
            let mods = p
                .requires
                .iter()
                .map(|id| engine::package::plugin_name(id).unwrap_or(id))
                .collect::<Vec<_>>()
                .join(", ");
            details.push(tr!(
                format,
                "Необходимые моды — {mods}",
                "Required mods — {mods}"
            ));
        }
        if details_requested && !p.runtimes.is_empty() {
            let runtimes = p
                .runtimes
                .iter()
                .map(|r| match r {
                    engine::package::Runtime::AsiLoader => {
                        tr!("загрузчик ASI (dinput8.dll)", "ASI loader (dinput8.dll)")
                    }
                    engine::package::Runtime::ThreeDMigoto => "3DMigoto",
                })
                .collect::<Vec<_>>()
                .join(", ");
            details.push(tr!(
                format,
                "Компоненты — {runtimes}",
                "Components — {runtimes}"
            ));
        }
    }
    let add_runtime = p.kind == Kind::Shader
        && engine::package::is_package(&p.id)
        && !p
            .files
            .iter()
            .any(|f| f.eq_ignore_ascii_case("Binaries/Retail/z_3dmigoto.asi"));
    if !details_requested {
        if add_runtime {
            details.push(
                tr!(
                    "Для эффекта хаб также установит плагин 3DMigoto из библиотеки.",
                    "The hub will also install the 3DMigoto plugin from your library."
                )
                .into(),
            );
        } else if p
            .files
            .iter()
            .any(|f| f.to_ascii_lowercase().ends_with(".asi"))
        {
            details.push(tr!("В комплекте есть плагин.", "Includes a plugin.").to_owned());
        }
        if p.id == "frame-lab-replay" {
            details.push(
                tr!(
                    "Для просмотра данных в повторах запустите MKX через хаб.",
                    "Launch MKX through the hub to see frame data in replays."
                )
                .into(),
            );
        }
        let replaced = p
            .files
            .iter()
            .filter(|f| engine::stock::lookup(f).is_some())
            .count();
        let added = p.files.len() - replaced + usize::from(add_runtime);
        details.push(if replaced == 0 {
            tr!(format, "Новых файлов — {added}.", "New files — {added}.")
        } else if added == 0 {
            tr!(
                format,
                "Файлов на замену — {replaced}.",
                "Files to replace — {replaced}."
            )
        } else {
            tr!(
                format,
                "Новых файлов — {added}, на замену — {replaced}.",
                "New files — {added}, replacements — {replaced}."
            )
        });
        return details.join("\n");
    }
    if p.id == "frame-lab-replay" {
        details.push(tr!("Для панели в повторе нужны включённый хаб и MKXFrameLab.ini с Demo=0. Существующий INI остаётся на месте.", "The replay panel needs hub integration and MKXFrameLab.ini with Demo=0. An existing INI is kept.").to_owned());
    }
    if p.kind == Kind::Shader {
        details.push(tr!("Для эффектов нужен модуль шейдеров. Один набор шейдеров может замещать файлы другого.","Effects require a shader runtime. Only one package can use a given shader file at a time.").into());
        if p.files.iter().any(|f| f.ends_with(".asi")) {
            details.push(tr!("Графический модуль загружается как ASI. Системные библиотеки Direct3D не заменяются.","The graphics module loads as an ASI. System Direct3D libraries are not replaced.").into());
        }
    }
    if add_runtime {
        details.push(tr!("Нужен совместимый модуль из библиотеки. Хаб установит его в Binaries/Retail/z_3dmigoto.asi вместе с эффектом.", "Requires a compatible library runtime. The hub will install Binaries/Retail/z_3dmigoto.asi with the effect.").to_owned());
    }
    if engine::package::is_package(&p.id) && p.method() == Method::Composite {
        details.push(tr!("Комплект содержит игровые скрипты или общие ресурсы. Проверьте состав и требования автора перед установкой.","This package contains game scripts or shared resources. Review its files and the author’s requirements before installing.").into());
    }
    if p.loader.is_some() && p.kind != Kind::Loader {
        details.push(
            tr!(
                "Хаб не заменяет свой загрузчик версией из архива.",
                "The hub keeps its own loader instead of installing the one in the archive."
            )
            .into(),
        );
    }
    if p.status == Status::Ready && !matches!(p.method(), Method::Loader | Method::Unrecognized) {
        details.push(
            match p.method() {
                Method::Replace | Method::Patch | Method::Composite => tr!(
                    "При установке хаб сохранит оригиналы и заменит файлы.",
                    "Installation backs up and replaces the original files."
                ),
                _ => tr!(
                    "При установке хаб добавит файлы в папку игры.",
                    "Installation adds these files to the game folder."
                ),
            }
            .to_owned(),
        );
    }
    for target in &p.files {
        let action = if p.kind == Kind::Loader {
            tr!("Файл в игре", "Game file")
        } else if engine::stock::lookup(target).is_some() {
            tr!("Замена", "Replace")
        } else {
            tr!("Добавление", "Add")
        };
        details.push(format!("{action} · {target}"));
    }
    details.join("\n")
}

fn install_title(p: Option<&Package>) -> &'static str {
    match p.map(Package::category) {
        Some(Category::Skin) => tr!("Установить скин?", "Install skin?"),
        Some(Category::Arena) => tr!("Установить арену?", "Install arena?"),
        Some(Category::Effect) => tr!("Установить эффекты?", "Install effects?"),
        _ => tr!("Установить мод?", "Install mod?"),
    }
}

fn disable_title(p: Option<&Package>) -> &'static str {
    match p.map(Package::category) {
        Some(Category::Skin) => tr!("Отключить скин?", "Disable skin?"),
        Some(Category::Arena) => tr!("Отключить арену?", "Disable arena?"),
        Some(Category::Effect) => tr!("Отключить эффекты?", "Disable effects?"),
        _ => tr!("Отключить мод?", "Disable mod?"),
    }
}

fn selection<'a>(ctrl: &'a Controller, id: &str) -> Option<&'a Package> {
    ctrl.snapshot
        .library
        .iter()
        .find(|p| p.id == id)
        .or_else(|| ctrl.saved(id).map(|s| &s.package))
}

fn original_help(target: &str) -> String {
    let intro = tr!(
        "В игре файл изменён. Хаб сохранил его копию в библиотеке. Чтобы отключить замену, выберите оригинальный файл от этой версии MKX. Хаб проверит содержимое и сохранит оригинал отдельно.",
        "The game file was replaced. The hub saved a copy in your library. To disable the replacement, select the original file for this build. The hub will verify and save it separately."
    );
    let steam = tr!(
        "Если оригинала нет, сохраните копии других изменённых файлов. В библиотеке Steam откройте свойства Mortal Kombat X → Установленные файлы → Проверить целостность файлов игры. После проверки нажмите «Проверить папку» в хабе.",
        "If you have no original, back up your other modified files first. In the Steam library, open Mortal Kombat X → Properties → Installed Files → Verify integrity of game files. Then select Rescan game in the hub."
    );
    format!("{target}\n\n{intro}\n\n{steam}")
}

fn repair_details(
    ctrl: &Controller,
    problems: &[engine::reconcile::Problem],
    change: Option<&loader::Change>,
) -> String {
    let mut details = vec![
        tr!(
            "Хаб проверит файлы ещё раз. Остальные моды останутся включены.",
            "The hub will recheck the files. Other mods will stay enabled."
        )
        .to_owned(),
    ];
    for problem in problems {
        let name = selection(ctrl, problem.id())
            .map(display_name)
            .unwrap_or(problem.id());
        details.push(format!("\n{name}"));
        if let Some(dependency) = selection(ctrl, problem.id())
            .and_then(|p| p.conflicts.iter().find_map(|s| s.strip_prefix("requires/")))
        {
            details.push(tr!(
                format,
                "Не хватает мода {dependency}.",
                "Missing mod {dependency}."
            ));
        }
        if problem.library_missing() {
            details.push(tr!("Копия в библиотеке отсутствует или повреждена. Для повторной установки понадобятся исходные файлы.", "The library copy is missing or damaged. You will need the original mod files to reinstall it.").into());
        }
        let action = if problem.changed().next().is_some() {
            tr!(
                "Хаб оставит все найденные файлы на месте, вернёт недостающие оригиналы и заново проверит состав мода.",
                "The hub will keep all files in place, restore any missing originals and rescan the mod."
            )
        } else if problem.library_missing() {
            tr!(
                "Хаб отключит комплект по журналу установки и вернёт проверенные оригиналы.",
                "The hub will disable the package using its installation record and restore verified originals."
            )
        } else {
            tr!(
                "Хаб отключит комплект и вернёт оригиналы. Копия мода останется в библиотеке.",
                "The hub will disable the incomplete installation, restore originals and keep the library copy."
            )
        };
        details.push(action.into());
        for f in problem.changed() {
            details.push(format!("{}  {f}", tr!("Файл заменён", "Replaced")));
        }
        for f in problem.missing() {
            details.push(format!("{}  {f}", tr!("Файл отсутствует", "Missing")));
        }
        for f in problem.restored() {
            details.push(format!(
                "{}  {f}",
                tr!("Оригинал на месте", "Original restored")
            ));
        }
    }
    if let Some(change) = change {
        details.push(match change {
            loader::Change::Missing => tr!("\nФайл dinput8.dll отсутствует. Хаб вернёт свой загрузчик. Прежняя версия останется в резервной копии.", "\nThe dinput8.dll file is missing. The hub will restore its own loader and keep the previous version backed up."),
            loader::Change::Replaced(_)=>tr!("\nВ папке игры другой dinput8.dll. Хаб оставит его на месте и сохранит прежний загрузчик в резервной копии.", "\nA different dinput8.dll is present. The hub will keep it in place and preserve the previous loader backup.")
        }.into());
    }
    details.join("\n")
}

fn damaged(ui: &MainWindow, ctrl: &mut Controller, id: String, name: &str) {
    ui.set_manager_detail_source(-1);
    ui.set_manager_links(ModelRc::default());
    ctrl.pending = Some(Command::Locate(id));
    ui.set_manager_authors(false);
    ui.set_manager_launch(false);
    ui.set_manager_title(tr!("Копия мода повреждена", "Damaged mod copy").into());
    ui.set_manager_details(tr!(format,
        "«{name}»\n\nНажмите «Показать в папке» и перенесите выделенную папку в другое место. Затем нажмите «Проверить папку» и добавьте мод заново.",
        "{name}\n\nSelect Show in folder and move the selected folder out of the library. Then select Rescan game and add the mod again."
    ).into());
    ui.set_manager_accept(tr!("Показать в папке", "Show in folder").into());
    ui.set_manager_prompt(true);
}

pub(super) fn ask(ui: &MainWindow, ctrl: &mut Controller, command: Command, name: &str) {
    if let Command::Import(batch) = &command
        && let Some((incoming, existing)) = batch.additions().iter().find_map(|p| {
            ctrl.snapshot
                .library
                .iter()
                .find(|q| q.id == p.id && (ctrl.damaged_copy(q) || q.status == Status::Incomplete))
                .map(|q| (p, q))
        })
    {
        let name = display_name(incoming);
        if existing.status == Status::Incomplete {
            ui.invoke_notify(
                NoticeKind::Warning,
                tr!(
                    format,
                    "Сначала удалите неполную копию «{name}» через корзину.",
                    "Use the trash icon to delete the incomplete copy of {name} first."
                )
                .into(),
            );
        } else {
            damaged(ui, ctrl, incoming.id.clone(), name);
        }
        return;
    }
    let (title,details,verb)=match &command{
        Command::Authors=>(
            tr!("Авторам модов","For mod authors"),
            tr!("Добавьте mkxmod.json в корень папки или ZIP с модом. Хаб покажет игроку название, версию, файлы и особые требования перед установкой.\n\nВ author укажите автора, в description опишите мод. В homepage добавьте адрес страницы мода, в download — ссылку для скачивания.\n\nВ files укажите, какие файлы добавить или заменить. В requires перечислите моды, в requires_runtime — необходимые компоненты. В compatibility_note опишите требования к настройкам. Для сетевой игры есть поле online.\n\nБез манифеста хаб сам создаст описание в библиотеке и отметит, что игра по сети не проверена.\n\nВ папке MKX-Hub-ModKit вы найдёте инструкцию и восемь примеров без игровых файлов.",
                "Add mkxmod.json to the root of your mod folder or ZIP. The hub shows the name, version, files and requirements before installation.\n\nUse author for your name and description to describe the mod. Use homepage for the mod page and download for the download link.\n\nUse files to list additions and replacements, requires for other mods and requires_runtime for components. Describe any required settings in compatibility_note. Use online for online play compatibility.\n\nIf the manifest is missing, the hub creates one in the library and marks online play as untested.\n\nThe MKX-Hub-ModKit folder contains a guide and eight examples without game files.").into(),
            tr!("Сохранить примеры…","Save examples…")),
        Command::ChooseOriginal(target)=>(tr!("Нужен оригинал файла","Original file needed"),original_help(target),tr!("Указать оригинал…","Select original…")),
        Command::Detach(id)=>{
            let p=ctrl.snapshot.installed.iter().find(|p|p.id==*id);
            let title = disable_title(p);
            let note=if p.is_some_and(|p|p.files.iter().any(|f|engine::stock::lookup(f).is_some())) {
                tr!("Хаб вернёт оригиналы и уберёт файлы комплекта из игры. Копия останется в библиотеке.", "The hub will restore the originals, remove added files and keep a copy in your library.")
            }else{
                tr!("Хаб проверит сохранённую копию и уберёт файлы из игры. В библиотеке они останутся.", "The hub will verify the saved copy and remove the files from the game. They will remain in your library.")
            };
            (title,format!("{name}\n\n{note}"),tr!("Отключить","Disable"))
        },
        Command::Import(batch)=>{
            let packages=batch.additions();
            let skipped=batch.skipped();
            let copies=if skipped==0{String::new()}else{tr!(format,"\nПропущено копий — {skipped}.","\nCopies skipped — {skipped}.")};
            let mut paths=std::collections::BTreeSet::new();
            let clash=packages.iter().flat_map(|p|&p.files).any(|p|!paths.insert(p.to_ascii_lowercase()));
            let names=packages.iter().map(|p|describe(p,false)).collect::<Vec<_>>().join("\n\n");
            let info=tr!("Моды появятся в библиотеке. Файлы игры останутся без изменений.", "Mods will be added to your library. Game files will stay unchanged.");
            let variants=if clash{tr!("\n\nЕсли несколько модов заменяют один файл, включайте их по одному.", "\n\nIf mods replace the same file, enable only one at a time.")}else{""};
            (tr!("Добавить в библиотеку?", "Add to library?"),format!("{info}{copies}{variants}\n\n{names}"),tr!("Добавить","Add"))
        }
        Command::Enable(id) | Command::EnableSaved(id)=>{
            let p=selection(ctrl,id);
            let swap=p.and_then(|m|ctrl.manual_lab(m));
            let mut message=if let Some(current)=swap {
                let active=display_name(current);
                tr!(format,"Хаб заменит «{active}» на «{name}». При отключении вернётся прежняя версия.","The hub will replace {active} with {name}. Disabling it restores the previous version.")
            } else {
                tr!("Мод останется в игре после выхода из хаба. Чтобы вернуть исходные файлы, нажмите «Отключить».", "The mod stays installed after you exit the hub. Select Disable to restore the original files.").to_owned()
            };
            if p.is_some_and(super::requires_review) {
                message.push_str(tr!("\nМод может менять общие файлы игры или запускать код с вашими правами. Устанавливайте только моды, которым доверяете.", "\nThis mod may change shared files or run code with your permissions. Only install mods you trust."));
            }
            if p.is_some_and(|p|p.kind==Kind::Shader) && ctrl.extra {message.push_str(&format!("\n{}",launch::shader_warning()));}
            if p.is_some_and(|p| p.method()==Method::Replace) {
                message.push_str(tr!("\nСовместимость зависит от вашей установки MKX. Если игра не запустится, отключите эту замену.", "\nCompatibility depends on your MKX installation. If the game fails to start, disable this replacement in the hub."));
            }
            message.push_str(tr!("\nНе играйте с модами по сети.", "\nStay offline with mods."));
            let title=if swap.is_some() { tr!("Сменить версию Frame Lab?", "Switch Frame Lab versions?") } else { install_title(p) };
            let verb=if swap.is_some() {tr!("Сменить версию","Switch version")} else {tr!("Установить","Install")};
            let info = p.map(|m| if swap.is_some(){ online(m.online).to_owned() } else { describe(m, false) }).unwrap_or_default();
            (title,format!("{message}\n\n{info}"),verb)
        }
        Command::Switch(_,_) => (tr!("Сменить версию Frame Lab?", "Switch Frame Lab versions?"),format!("{name}\n\n{}",tr!("Хаб заменит активную версию. Хаб сохранит копию изменённых настроек.", "The hub will switch versions. Changed settings for a library mod are backed up.")),tr!("Сменить версию","Switch version")),
        Command::Disable(id) => {
            let title = disable_title(selection(ctrl, id));
            (title,format!("{name}\n\n{}",tr!("Хаб вернёт исходные файлы. Комплект останется в библиотеке.","The hub restores the original files and keeps this package in your library.")),tr!("Отключить","Disable"))
        },
        Command::Adopt(id) => {
            let title = disable_title(ctrl.snapshot.installed.iter().find(|p| p.id == *id));
            (title,format!("{name}\n\n{}",tr!("Хаб сохранит и проверит копию в библиотеке, затем уберёт файлы из игры. При запуске из Steam они тоже перестанут загружаться.", "The hub saves and verifies a copy in your library before removing the files from the game. They will no longer load when starting from Steam.")),tr!("Отключить","Disable"))
        },
        Command::PutBack(_) => (tr!("Вернуть мод в папку игры?", "Restore mod to game folder?"),format!("{name}\n\n{}",tr!("Мод снова будет установлен вручную и останется в игре после выхода из хаба. При наличии загрузчика он может работать и при запуске из Steam.", "This restores the manual installation. The mod will remain after you exit the hub and may load when you launch from Steam.")),tr!("Вернуть в игру","Restore to game")),
        Command::Remove(_) => (tr!("Удалить из библиотеки?", "Delete from library?"),format!("{name}\n\n{}",tr!("Копия в библиотеке будет удалена навсегда. Файлы игры, оригиналы и исходный архив сохранятся.", "This permanently deletes the library copy. Game files, original backups and the source archive are kept.")),tr!("Удалить","Delete")),
        Command::Hub(true) => (tr!("Включить функции хаба?", "Resume hub features?"),tr!("Хаб заново проверит папку игры и совместимость модов.","The hub will recheck the game folder and mod compatibility.").into(),tr!("Включить","Resume")),
        Command::Hub(false) => (tr!("Приостановить функции хаба?", "Pause in-game features?"),tr!("До включения или перезапуска хаба новые матчи не попадут в историю. Запись и оверлей будут недоступны. Привязка в папке игры сохранится.","History, recording and overlay are paused until you resume or restart the hub. Your game integration files stay in place.").into(),tr!("Приостановить","Pause")),
        Command::Repair(problems, loader) => (tr!("Изменения в папке игры","Game folder changes"), repair_details(ctrl,problems,loader.as_ref()),tr!("Применить","Apply")),
        Command::Restore if ctrl.stale => (tr!("Отключить все моды хаба?", "Disable all managed mods?"),tr!("Хаб не смог проверить всю папку. Чтобы повторить проверку, нажмите «Отмена» и «Проверить папку». При восстановлении хаб отключит все установленные им моды, включая исправные, и вернёт проверенные оригиналы.", "The folder check failed. To retry, select Cancel and Rescan game. Restoring will disable all mods installed by the hub, including working mods, and restore verified originals.").into(),tr!("Отключить все","Disable all")),
        Command::Restore => (tr!("Отключить моды?", "Disable mods?"),tr!("Хаб отключит установленные через него моды и скины и вернёт исходные файлы. Настройки связи с игрой, записи и оверлея сохранятся. Установленные вручную моды останутся в папке игры.","The hub will disable the mods and skins it installed and restore the original files. Integration, recording and overlay settings stay the same. Manually installed mods remain in the game folder.").into(),tr!("Отключить моды","Disable mods")),
        Command::Rebuild=>(tr!("Пересобрать библиотеку модов?", "Rebuild mod library?"),tr!("Хаб сохранит прежний индекс и проверит файлы библиотеки заново. Игра и история матчей останутся без изменений.", "The hub will keep the old index and check library files again. This leaves the game and match history unchanged.").into(),tr!("Пересобрать","Rebuild")),
        Command::Connect=>(tr!("Настроить связь с MKX?", "Connect to MKX?"),tr!("Хаб добавит настройки связи и установит свой загрузчик, если его нет. Установленные вручную моды смогут загружаться и при запуске из Steam. Чтобы убрать привязку, выберите «Отключить связь» в настройках игры.", "The hub adds its configuration and installs its loader if missing. Manual mods may also load from Steam. To undo, select Disconnect in Game settings.").into(),tr!("Настроить связь","Set up")),
        Command::Loader(true)=>(tr!("Установить загрузчик хаба?", "Use the hub loader?"),tr!("Сторонний загрузчик не загружает плагин хаба. Хаб сохранит исходный dinput8.dll и заменит его проверенной версией. Вернуть прежний файл можно на этой же вкладке.", "The third-party loader does not load the hub plugin. The hub backs up dinput8.dll and replaces it with the verified loader. You can restore the previous file here.").into(),tr!("Заменить","Replace")),
        Command::Loader(false)=>(tr!("Вернуть прежний загрузчик?", "Restore previous loader?"),tr!("Хаб восстановит именно тот dinput8.dll, который был здесь до замены. Запись и оверлей могут перестать работать.", "Restores the exact dinput8.dll installed before the change. Recording and the overlay may stop working.").into(),tr!("Вернуть","Restore")),
        Command::Previous(prev)=>{
            let note=tr!("Включатся следующие моды. Не играйте с ними по сети.", "These mods will be enabled. Stay offline with mods.");
            let trust=if prev.ids.iter().any(|id|selection(ctrl,id).is_some_and(super::requires_review)){tr!("\nНабор содержит непроверенные моды. Включайте только код, которому доверяете.","\nContains unverified mods. Enable only code you trust.")}else{""};
            (tr!("Применить сохранённый набор?", "Apply saved selection?"),format!("{note}{trust}\n\n{name}"),tr!("Применить","Apply"))
        }
        Command::Launch(plan)=>(tr!("Запуск Mortal Kombat X","Launch Mortal Kombat X"),plan.description(),tr!("Запустить","Launch")),
        _=>return,
    };
    ui.set_manager_detail_source(-1);
    ui.set_manager_links(ModelRc::default());
    ui.set_manager_authors(matches!(command, Command::Authors));
    ui.set_manager_launch(matches!(command, Command::Launch(_)));
    ctrl.pending = Some(command);
    ui.set_manager_title(title.into());
    ui.set_manager_details(details.into());
    ui.set_manager_accept(verb.into());
    ui.set_manager_prompt(true);
}

pub(super) fn details(ui: &MainWindow, ctrl: &mut Controller, index: i32) {
    let mut restore = None;
    ui.set_manager_detail_source(-1);
    ui.set_manager_editing(false);
    let mut sources = ModelRc::default();
    let (title, details) = if index == 0 {
        (tr!("Функции MKX Hub","MKX Hub features"),tr!(
            "Плагин хаба ведёт историю, записывает бои и показывает оверлей. Пауза приостановит эти функции до включения или перезапуска хаба.\n\nЧтобы убрать привязку плагина из папки MKX, откройте «Настройки» → «Игра» → «Отключить связь». Библиотека сохранится.",
            "The hub plugin tracks history, records matches and displays the overlay. Pause stops these features until you resume or restart the hub.\n\nTo remove the binding from the game folder, choose Settings → Game → Disconnect. Your library stays intact."
        ).to_owned())
    } else {
        let Some(p) = ctrl.package(index) else { return };
        if ctrl.damaged_copy(p) {
            let name = display_name(p).to_owned();
            damaged(ui, ctrl, p.id.clone(), &name);
            return;
        }
        sources = links(p);
        if can_rename(p) && ui.get_session_owner() && !ctrl.recovery() && !ctrl.is_saved_row(index)
        {
            ui.set_manager_detail_source(index);
            ui.set_manager_original_name(p.name.as_str().into());
            ui.set_manager_name(display_name(p).into());
        }
        let can_switch = !ctrl.is_saved_row(index) && super::switchable(p, ctrl.active_lab());
        let note = if can_switch {
            tr!(
                "При установке хаб сменит активную версию Frame Lab.",
                "Installing this version switches the active Frame Lab version."
            )
            .to_owned()
        } else {
            super::entry(p).note.to_string()
        };
        let mut lines = vec![note, describe(p, true)];
        if ui.get_manager_detail_source() > 0 && (ui.get_game_running() || ui.get_game_starting()) {
            lines.insert(
                0,
                tr!(
                    "Чтобы переименовать мод, закройте MKX.",
                    "Close MKX to rename this mod."
                )
                .into(),
            );
        }
        if p.kind == Kind::Loader && ctrl.loader == Some(loader::State::Foreign) {
            lines.insert(0, tr!("Закройте MKX. Перенесите dinput8.dll из Binaries\\Retail в отдельную папку, чтобы сохранить копию. Затем нажмите «Проверить папку» и «Настроить» в строке MKX Hub.",
                "Close MKX. Move dinput8.dll from Binaries\\Retail to a separate folder for safekeeping. Then select Rescan game and Set up next to MKX Hub.").into());
        }
        if p.kind == Kind::Shader && ctrl.extra {
            lines.push(launch::shader_warning().to_owned());
        }
        if p.needs_original() {
            lines.insert(0, original_help(&p.conflicts[0]));
        } else if !can_switch && let Some(message) = blocked_by(&ctrl.snapshot, p) {
            lines.insert(0, message);
        }
        if !ctrl.recovery()
            && p.status != Status::Incomplete
            && ui.get_manager_can_edit()
            && ctrl.saved(&p.id).is_some_and(|s| s.can_restore())
        {
            restore = Some(Command::PutBack(p.id.clone()));
            lines.insert(0, tr!("«Вернуть в игру» восстанавливает прежнюю ручную установку. Файлы останутся в игре после выхода из хаба и могут загружаться при запуске из Steam.", "Restore to game returns the previous manual installation. Files remain after exiting the hub and may load when launching from Steam.").to_owned());
        }
        let title = match p.category() {
            Category::Skin => tr!("Сведения о скине", "Skin details"),
            Category::Arena => tr!("Сведения об арене", "Arena details"),
            Category::Effect => tr!("Сведения об эффектах", "Effect details"),
            _ => tr!("Сведения о моде", "Mod details"),
        };
        (title, lines.join("\n\n"))
    };
    ui.set_manager_authors(false);
    ui.set_manager_launch(false);
    ui.set_manager_title(title.into());
    ui.set_manager_details(details.into());
    ui.set_manager_links(sources);
    ui.set_manager_accept(if restore.is_some() {
        tr!("Вернуть в игру", "Restore to game").into()
    } else {
        SharedString::default()
    });
    ctrl.pending = restore;
    ui.set_manager_prompt(true);
}

#[cfg(test)]
#[test]
fn short_effect_summary_counts_the_runtime_once() {
    let mut p = Package {
        id: format!("pack-{}", "1".repeat(64)),
        kind: Kind::Shader,
        name: "Example".into(),
        status: Status::Ready,
        files: vec!["Binaries/Retail/ShaderFixes/lighting.txt".into()],
        conflicts: vec![],
        size: 1,
        sha256: String::new(),
        online: Default::default(),
        compatibility_note: String::new(),
        naming: Default::default(),
        attribution: Default::default(),
        requires: vec![],
        runtimes: vec![],
        import_key: String::new(),
        loader: None,
    };
    let empty = describe(&p, true);
    assert!(!empty.contains(tr!("Описание автора", "Author’s description")));
    p.attribution.description = "Gold lightning.\n\nPress F9.".into();
    let card = describe(&p, true);
    assert!(card.contains(&p.attribution.description));
    assert!(card.contains(group_title(Category::Effect)));
    assert_eq!(
        install_title(Some(&p)),
        tr!("Установить эффекты?", "Install effects?")
    );
    let brief = describe(&p, false);
    assert!(!brief.contains(&p.attribution.description));
    assert!(brief.contains("3DMigoto") && brief.contains("2.") && !brief.contains("Binaries"));
    p.files.push("Binaries/Retail/z_3dmigoto.asi".into());
    let included = describe(&p, false);
    assert!(included.contains("2.") && !included.contains("3DMigoto"));
    p.kind = Kind::Loader;
    assert!(describe(&p, true).contains(tr!("Файл в игре", "Game file")));
}
