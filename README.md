# VK Music для GTA VI (1.0.2.1 · VODKA / Larp / VISE)

[![Build & Release](https://github.com/Yuskay0/VK-Music-GTA-VI/actions/workflows/build-release.yml/badge.svg)](https://github.com/Yuskay0/VK-Music-GTA-VI/actions/workflows/build-release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-x86__64--pc--windows--msvc-orange.svg)](asi/Cargo.toml)
[![LibertyCity.ru](https://img.shields.io/badge/LibertyCity.ru-GTA%20VI%20Mods-2ea44f.svg)](https://libertycity.ru/files/gta-6/250903-vk-music-radiostancija-vk-muzyki-na.html)

[English version](README.en.md)

Добавляет радиостанцию **VK Music** в колесо радио GTA VI: живой 3D-звук через микшер самой игры (динамики авто, затухание при выходе, наушники пешком), живые обложки треков, выравнивание громкости по ITU-R BS.1770-4, передачу BPM для анимаций персонажа и встроенную блокировку рекламы VK Музыки.

**[Скачать установщик (Install-VK-Music.cmd)](https://github.com/Yuskay0/VK-Music-GTA-VI/releases/latest/download/Install-VK-Music.cmd)** · **[Скачать ZIP](https://github.com/Yuskay0/VK-Music-GTA-VI/releases/latest/download/VK-Radio-win-x64.zip)** · [Все релизы](https://github.com/Yuskay0/VK-Music-GTA-VI/releases)

> Мод также опубликован на моддинг-площадке **[LibertyCity.ru](https://libertycity.ru/files/gta-6/250903-vk-music-radiostancija-vk-muzyki-na.html)**. Исходный код и свежие сборки всегда выходят здесь на GitHub.

![VK Music на колесе радио GTA VI с живой обложкой и названием трека](docs/screenshot.png)

---

## Как это работает

- Мод состоит из **двух файлов** в папке `mods`: `vk_radio.asi` (~1 МБ) и `vk_radio.toml`.
- При запуске игры плагин в отдельном фоновом потоке поднимает **иконку в системном трее** и встроенный плеер на базе системного **Microsoft Edge WebView2** (встроен в Windows 10/11).
- При первом запуске окно входа в VK откроется автоматически. Достаточно **один раз** войти в аккаунт (логин/пароль или QR-код), после чего сессия сохраняется в `%LOCALAPPDATA%\VKRadio\Profile\`.
- По умолчанию окно плеера открывается при каждом запуске GTA VI (чтобы сразу видеть плеер и не искать его в трее). Если вы предпочитаете запуск свёрнутым в трей, просто снимите галочку **«Окно при старте»** в верхней панели окна (или в меню значка в трее) — выбор запоминается автоматически, а музыка всё равно стартует сама при выборе станции **VK Music**.
- Звук захватывается изолированно с процесса WebView2 через Windows WASAPI Process Loopback и подаётся прямо в 3D-микшер игры, не смешиваясь со звуками других программ.
- **Встроенное обновление внутри `vk_radio.asi`:** при выходе новой версии на GitHub прямо в окне VK Музыки появляется плашка с кнопками **«Обновить сейчас»** (скачивает новый `.asi`, проверяет SHA-256 и безопасно подменяет файл к следующему перезапуску игры, не трогая `vk_radio.toml`) и **«GitHub»** (открывает страницу релиза). Отключается в `vk_radio.toml` через `check_updates = false`.

---

## Установка и обновление

### Способ 1: Автоматический установщик (`Install-VK-Music.cmd`)
1. Закройте GTA VI и скачайте **[Install-VK-Music.cmd](https://github.com/Yuskay0/VK-Music-GTA-VI/releases/latest/download/Install-VK-Music.cmd)**.
2. Запустите файл и нажмите **Enter** (`[1] Установить или обновить VK Music`).
   - Установщик сам скачает актуальную версию с GitHub, проверит контрольную сумму SHA-256, найдёт `%LOCALAPPDATA%\VODKA\mods\` (или другую папку модов) и обновит `vk_radio.asi`, **не трогая ваши настройки в `vk_radio.toml`**.
   - В этом же меню есть пункты `[2] Удалить` и `[3] Сбросить вход в VK` (для смены аккаунта).

### Способ 2: Вручную (2 файла)
1. Скачайте `VK-Radio-win-x64.zip` из раздела **[Releases](https://github.com/Yuskay0/VK-Music-GTA-VI/releases)**.
2. Скопируйте `vk_radio.asi` и `vk_radio.toml` в папку модов `%LOCALAPPDATA%\VODKA\mods\`.
3. Запустите GTA VI через VODKA / Larp / VISE:
   - При первом запуске откроется окно **VK Music · Вход и настройка** — войдите в аккаунт VK и закройте окно (оно свернётся в трей).
   - Выберите станцию **VK Music** на колесе радио.

> **Свой логотип станции:** положите квадратный файл `logo.png` (256×256) рядом с `vk_radio.asi` и перезапустите игру.
> **Сменить аккаунт VK / сбросить вход:** закройте игру и удалите (или переименуйте) папку `%LOCALAPPDATA%\VKRadio\Profile\`, либо выберите пункт `[3]` в `Install-VK-Music.cmd`.
> **Требования:** Windows 10 (сборка 20348+) или Windows 11, Microsoft Edge WebView2 Runtime (предустановлен в Windows 10/11).

---

## Управление (все клавиши перебинживаются в `vk_radio.toml`)

| Действие | Клавиатура (по умолчанию) | Геймпад Xbox | Геймпад DualSense / DS4 |
|---|---|---|---|
| Следующий трек | `PageDown` | `D-Pad Влево` + `B` | `D-Pad Влево` + `Круг` |
| Предыдущий трек | `PageUp` | `D-Pad Влево` + `X` | `D-Pad Влево` + `Квадрат` |
| Громче (+2 дБ) | `Ctrl + ↑` | `D-Pad Влево` + `RT` | ползунок в окне трея |
| Тише (-2 дБ) | `Ctrl + ↓` | `D-Pad Влево` + `LT` | ползунок в окне трея |
| Открыть/скрыть окно VK | клик по значку в трее (или `key_toggle_window` в `.toml`) | — | — |

При изменении громкости новое значение в дБ на секунду отображается прямо на колесе радио.

### Встроенная антиреклама и расширения
- Галочка **«Антиреклама»** включена по умолчанию: мод блокирует известные рекламные домены и эндпоинты VK на сетевом уровне WebView2 (`asi/src/adblock.rs`) и отключает аудиорекламу и промо в JS-мосте (`assets/vk_bridge.js`).
- При желании можно подключить любые распакованные расширения Chrome/Edge: нажмите кнопку **«Расширения»** в окне плеера (откроет `%LOCALAPPDATA%\VKRadio\Extensions\`), положите туда папку с `manifest.json` и перезапустите игру.

---

## Прозрачность и приватность

- **Открытый исходный код:** вся реализация на Rust и JS (`asi/src/` и `assets/vk_bridge.js`) полностью открыта в этом репозитории.
- **Сборка в GitHub Actions:** релизные бинарники собираются публичным workflow [`.github/workflows/build-release.yml`](.github/workflows/build-release.yml) на серверах GitHub (`windows-latest`) с прогоном unit-тестов, публикацией `SHA256SUMS.txt` и криптографической аттестацией **GitHub Artifact Attestations** (Sigstore). Проверить скачанный файл можно через GitHub CLI:
  ```bash
  gh attestation verify vk_radio.asi --owner Yuskay0
  ```
- **Хранение данных:** cookies и сессия VK хранятся только локально в `%LOCALAPPDATA%\VKRadio\Profile\` внутри стандартного профиля Edge WebView2.

---

## Сборка из исходников

```powershell
git clone https://github.com/Yuskay0/VK-Music-GTA-VI.git
cd VK-Music-GTA-VI/asi
cargo test --lib
cargo build --release --target x86_64-pc-windows-msvc
# Готовый плагин: target\x86_64-pc-windows-msvc\release\vk_radio.dll -> переименовать в vk_radio.asi
```

---

## Благодарности и лицензия

Распространяется под лицензией [MIT](LICENSE). Основано на открытых проектах [`c4k3ss/GTA-VI-Spotify-Radio`](https://github.com/c4k3ss/GTA-VI-Spotify-Radio) и [`imkyku/gta-vi-soundcloud-radio`](https://github.com/imkyku/gta-vi-soundcloud-radio) — подробнее см. [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
