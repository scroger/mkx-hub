<h1 align="center"><img src="app/icons/launcher.svg" width="32" height="32" alt=""> MKX Hub</h1>

<p align="center">
  <strong>Русский</strong> · <a href="README.md">English</a>　·　<a href="https://github.com/scroger/mkx-hub/releases/download/v1.0.0-beta.1/MKX-Hub-v1.0.0-beta.1.zip"><strong>Скачать бету для Windows</strong></a>　·　<a href="FEATURES.ru.md">Руководство</a>
</p>

**MKX Hub** сохраняет ваши бои в Mortal Kombat X. Найдите нужный матч, откройте его прямо в игре и посмотрите по кадрам, где соперник пробил вашу защиту.

- **История матчей.** Ищите бои по нику, персонажу или вариации. Если вы играли с одним соперником несколько раз подряд, хаб объединит бои в сет и посчитает победы.
- **Повторы.** Меняйте скорость, ставьте бой на паузу и делитесь записью с друзьями. Для просмотра нужна сама игра.
- **Профиль.** Смотрите, как часто вы побеждаете за каждого бойца и с кем вам сложнее всего играть.
- **В игре.** Нажмите **Ctrl+1** или правый стик **RS**, чтобы открыть хаб. В меню, повторах и тренировке **F1** покажет подсказку по клавишам.

[Все возможности и управление](FEATURES.ru.md) · [Что входит в первую бету](CHANGELOG.ru.md)

## Установка

Нужны **Windows 10 или 11 x64** и **Mortal Kombat X в Steam**.

1. Закройте игру. Скачайте [MKX-Hub-v1.0.0-beta.1.zip](https://github.com/scroger/mkx-hub/releases/download/v1.0.0-beta.1/MKX-Hub-v1.0.0-beta.1.zip) и [проверьте файл](#проверка-файла).
2. Распакуйте весь архив в отдельную папку **вне папки игры**. Запустите `MKX-Hub.exe`.
3. Когда хаб предложит подключиться к игре, нажмите **Установить** или **Подключить**. Для записи, просмотра и оверлея хаб добавит загрузчик в папку игры или подключится к уже установленному.
4. Нажмите **Играть**. Оставьте хаб открытым или сверните его. После боя откройте **Историю матчей** и нажмите **▶** рядом с нужным матчем.

По умолчанию хаб сохраняет все поддерживаемые матчи. Изменить это можно в разделе **Настройки → История матчей → Сохранение повторов**. Чтобы получать следующие беты, включите проверку обновлений и **Бета-версии** в разделе **Настройки → Приложение**.

**После переустановки Windows или переноса хаба на другой компьютер история онлайн-матчей не сохранится.**

## Проверка файла

Скачайте [SHA256SUMS](https://github.com/scroger/mkx-hub/releases/download/v1.0.0-beta.1/SHA256SUMS) в папку с архивом. Откройте эту папку в Проводнике. Введите `powershell` в адресной строке и нажмите **Enter**. Скопируйте команду в открывшееся окно и нажмите **Enter**.

```powershell
(Get-FileHash .\MKX-Hub-v1.0.0-beta.1.zip -Algorithm SHA256).Hash
```

Откройте `SHA256SUMS` в Блокноте. Сравните результат с кодом слева от названия вашего ZIP. Большие и маленькие буквы считаются одинаковыми. Если значения отличаются, не запускайте хаб.

Windows может показать [предупреждение SmartScreen](https://learn.microsoft.com/ru-ru/windows/apps/package-and-deploy/smartscreen-reputation). У этой беты нет подписи издателя Windows. Не отключайте защиту.

<details>
<summary>Как проверить подпись выпуска и сборку GitHub</summary>

Установите [minisign](https://jedisct1.github.io/minisign/) и положите [SHA256SUMS.minisig](https://github.com/scroger/mkx-hub/releases/download/v1.0.0-beta.1/SHA256SUMS.minisig) рядом с `SHA256SUMS`.

```powershell
minisign -Vm SHA256SUMS -P RWSYufJBykxTNhRQkdAbqyWUcdvbuJlmShsFaaHgyWhjH8jWS5pTRzve
```

Подпись должна пройти проверку. В подписанном комментарии должна быть версия `MKX Hub 1.0.0-beta.1`. При ошибке не запускайте файл. [Открытые ключи проекта](keys/)

Если установлен [GitHub CLI](https://cli.github.com/manual/gh_attestation_verify), можно проверить, что архив собран из этого репозитория.

```powershell
gh attestation verify MKX-Hub-v1.0.0-beta.1.zip --repo scroger/mkx-hub
```

</details>

## Сборка из исходников

<details>
<summary>Собрать ZIP самостоятельно на Windows</summary>

Установите [Git для Windows](https://gitforwindows.org/), [Rust](https://rustup.rs/), инструменты сборки Visual Studio для C++ с Windows SDK и [7-Zip](https://www.7-zip.org/). В Git Bash с доступными командами `cargo` и `7z` выполните эти команды.

```bash
git clone --branch v1.0.0-beta.1 --depth 1 https://github.com/scroger/mkx-hub.git
cd mkx-hub
cargo build --release --workspace --locked
./scripts/package.sh 1.0.0-beta.1
```

Скрипт скачает и проверит загрузчик Ultimate ASI Loader. Готовый ZIP появится в папке `dist`. При повторной сборке скрипт очищает эту папку.

</details>

## Ошибки и идеи

[Сообщить об ошибке](https://github.com/scroger/mkx-hub/issues/new?template=bug_report.yml) · [Предложить идею](https://github.com/scroger/mkx-hub/issues/new?template=feature_request.yml)

Напишите, какой версией хаба вы пользуетесь, что нажали и что произошло. В самом хабе обе формы доступны в разделе **О программе**.

## Участие в проекте

Проверяйте новые версии, помогайте с переводом или предлагайте изменения в коде. [Как помочь](CONTRIBUTING.ru.md)

## Лицензия

Код MKX Hub распространяется по [GPL-3.0 или более поздней версии](LICENSE). [Сторонние компоненты](THIRD-PARTY.txt)

MKX Hub — неофициальный проект. Он не связан с Warner Bros. и NetherRealm Studios.
