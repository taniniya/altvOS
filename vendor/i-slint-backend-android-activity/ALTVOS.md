Локальная копия i-slint-backend-android-activity 1.16.1 из crates.io.
Исходные тексты и лицензии сохранены. Изменения altvOS помечены в коде.

- androidwindowadapter.rs освобождает поверхность Skia при TerminateWindow.
  Штатный InitWindow создаёт новую поверхность при возврате.
- androidwindowadapter.rs пробрасывает клавиши TV-пультов и мостов iPhone:
  Info/Guide/TvContentsMenu/TvMediaContextMenu/ButtonX → Key::Menu,
  MediaPlayPause/MediaPlay/MediaPause → Key::Pause,
  ButtonA/ButtonSelect → Key::Return, ButtonB → Key::Back.
- lib.rs учитывает время отрисовки при расчёте паузы между кадрами анимации.
  Для дисплеев 60 Гц таймер запрашивает пробуждение через 14 мс от начала
  кадра с запасом на планирование. Запрошенный из AfterRendering кадр
  получает тот же срок, даже если анимация Slint уже закончилась. Интервал обмена буферов EGL остаётся 1.

- После 750 мс без перерисовки lib.rs вызывает trim_idle локального
  рендерера Skia и просит Bionic вернуть свободные страницы через M_PURGE.
  При Stop очистка запланирована через 300 мс. Новый кадр откладывает очистку.

При обновлении Slint проверить, можно ли убрать локальные изменения и секцию patch.crates-io.
