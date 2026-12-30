<div align="center">

<img src="docs/altvos-banner.jpg" alt="altvOS" width="720">

<p><strong>Альтернативный домашний экран для Android TV в стиле tvOS.</strong></p>

<p><a href="https://github.com/glukhsergey/altvOS/releases/latest"><img src="https://img.shields.io/github/v/release/glukhsergey/altvOS?style=flat&label=Release" alt="Release"></a>
<a href="https://github.com/glukhsergey/altvOS/releases"><img src="https://img.shields.io/github/downloads/glukhsergey/altvOS/total?style=flat&logo=github&label=Downloads" alt="Downloads"></a>
<a href="https://github.com/glukhsergey/altvOS/stargazers"><img src="https://img.shields.io/github/stars/glukhsergey/altvOS?style=flat&logo=github&label=Stars" alt="Stars"></a>
<img src="https://img.shields.io/badge/Android_TV-8.0%2B-3DDC84?style=flat&logo=android&logoColor=white" alt="Android TV 8.0+">
<img src="https://img.shields.io/badge/status-in%20development-5965D8?style=flat" alt="В разработке">
<a href="LICENSE"><img src="https://img.shields.io/github/license/glukhsergey/altvOS?style=flat&label=License" alt="GPL-3.0"></a></p>

<p><a href="https://github.com/glukhsergey/altvOS/releases/latest"><img src="https://img.shields.io/badge/DOWNLOAD-APK-0A84FF?style=for-the-badge&logo=android&logoColor=white" alt="Скачать APK"></a>
<a href="https://t.me/altvOS"><img src="https://img.shields.io/badge/TELEGRAM-Community-26A5E4?style=for-the-badge&logo=telegram&logoColor=white" alt="Telegram"></a>
<a href="https://github.com/glukhsergey/altvOS/issues"><img src="https://img.shields.io/badge/GITHUB-Issues-24292F?style=for-the-badge&logo=github&logoColor=white" alt="Сообщить об ошибке"></a>
<a href="#поддержать-altvos"><img src="docs/support/support.svg" alt="Поддержать altvOS"></a></p>

<p><a href="README.md">English</a> · <strong>Русский</strong></p>

</div>

## О проекте

altvOS меняет главный экран телевизора или приставки. Android TV и установленные приложения остаются на месте. Для управления достаточно пульта.

- **Приложения.** Перемещайте приложения в сетке и держите любимые под рукой в Dock. Ненужные значки можно скрыть и позже вернуть.
- **Быстрые настройки.** Откройте настройки Wi-Fi, выберите параметры звука или установите таймер сна.
- **Обои.** Выберите свои фотографии или изображения с Wallhaven. Настройте затемнение фона и частоту смены обоев.
- **Обновления.** Проверяйте наличие новых версий и устанавливайте их прямо из лаунчера.

altvOS — нативное приложение для Android с интерфейсом на Rust и Slint.

## Первая настройка

Язык интерфейса можно выбрать при запуске мастера или в разделе **Настройки → Основные → Язык altvOS**. Поддерживаются английский, русский, испанский, турецкий, упрощённый и традиционный китайский и арабский. Кнопка «Назад» откладывает настройку. Вернуться к мастеру можно в разделе **Настройки → Система**.

Фото профиля необязательно. Выберите аккаунт в системном окне Android. Если устройство поддерживает авторизацию Google, altvOS загрузит фото выбранного аккаунта и сохранит копию на устройстве. Отключение фото в разделе **Оформление** удалит копию. Согласие на показ локального фото из предыдущей версии не включает доступ к Google. Чтобы сменить источник, отключите прежнее фото и выберите аккаунт.

## Скриншоты

<a href="docs/screenshots/home.png"><img width="100%" src="docs/screenshots/home.png" alt="Главный экран"></a>

<table>
  <tr>
    <td align="center" width="50%"><a href="docs/screenshots/apps.png"><img src="docs/screenshots/apps.png" alt="Сетка приложений"></a><br>Сетка приложений</td>
    <td align="center" width="50%"><a href="docs/screenshots/quick-controls.png"><img src="docs/screenshots/quick-controls.png" alt="Центр управления"></a><br>Центр управления</td>
  </tr>
  <tr>
    <td align="center" width="50%"><a href="docs/screenshots/do-not-disturb.png"><img src="docs/screenshots/do-not-disturb.png" alt="Не беспокоить"></a><br>Не беспокоить</td>
    <td align="center" width="50%"><a href="docs/screenshots/setup.png"><img src="docs/screenshots/setup.png" alt="Мастер первоначальной настройки"></a><br>Мастер первоначальной настройки</td>
  </tr>
  <tr>
    <td align="center" width="50%"><a href="docs/screenshots/settings.png"><img src="docs/screenshots/settings.png" alt="Настройки"></a><br>Настройки</td>
    <td align="center" width="50%"><a href="docs/screenshots/appearance.png"><img src="docs/screenshots/appearance.png" alt="Оформление"></a><br>Оформление</td>
  </tr>
  <tr>
    <td align="center" width="50%"><a href="docs/screenshots/wallpaper.png"><img src="docs/screenshots/wallpaper.png" alt="Обои"></a><br>Обои</td>
    <td align="center" width="50%"><a href="docs/screenshots/screen-timeout.png"><img src="docs/screenshots/screen-timeout.png" alt="Отключение экрана"></a><br>Отключение экрана</td>
  </tr>
</table>

## Поддержать altvOS

<p align="center"><img src="docs/support/banner.svg" width="100%" alt=""></p>

<p align="center"><strong>Нравится altvOS? Угостите меня кофе ☕</strong></p>

<p align="center">
Я хочу, чтобы даже на недорогой приставке меню открывалось мгновенно, а анимации оставались плавными. Ваша поддержка помогает мне уделять больше времени разработке и тестировать altvOS на разных телевизорах.
</p>

<p align="center">
  <a href="https://www.donationalerts.com/r/altvos"><img src="docs/support/donate-ru.svg" alt="Поддержать через DonationAlerts"></a>
</p>

### Перевод в криптовалюте

<img src="docs/support/usdt.svg" width="22" height="22" align="absmiddle" alt=""> **USDT** · TRON

```
TF7NbTLVeG1a2FjqyYNQs4nRud75112DAT
```

<img src="docs/support/gram.svg" width="22" height="22" align="absmiddle" alt=""> **GRAM** · W5

```
UQC_wnnF1R2guaMZZInobXLunFX2GSuq-H8HMurfKT0lhMTg
```

<img src="docs/support/eth.svg" width="22" height="22" align="absmiddle" alt=""> **ETH** · Ethereum

```
0xe067ae43923d3ba7a1b7ed3607a775833af33eb1
```

<p align="center">
  <strong>Спасибо, что делаете altvOS лучше вместе со мной!&nbsp;❤️</strong><br>
  Можно также <a href="https://github.com/glukhsergey/altvOS">поставить звезду на GitHub</a>, рассказать о проекте друзьям или <a href="https://t.me/altvOS">поделиться отзывом</a>.
</p>

## Скачать и установить

**Требования:** Android TV 8.0 (API 26) или новее. Совместимость с конкретной моделью и прошивкой может отличаться.

1. Откройте [последний релиз](https://github.com/glukhsergey/altvOS/releases/latest).
2. В разделе **Assets** скачайте APK для вашей платформы.
3. Перенесите APK на телевизор и установите его. Если Android запросит разрешение на установку из используемого файлового менеджера, подтвердите его.
4. Откройте altvOS из списка приложений, пока прежний лаунчер ещё включён. Проверьте управление пультом и запуск приложений.

### Назначить altvOS главным экраном

После проверки выберите altvOS в качестве домашнего экрана по умолчанию, если такая возможность есть в прошивке (обычно «Настройки» → «Приложения» → «Приложения по умолчанию» → «Главный экран»). Названия пунктов и доступность выбора зависят от производителя.

Чтобы вернуться к прежнему лаунчеру, выберите его снова в тех же настройках. Не удаляйте штатный лаунчер только ради знакомства с altvOS.

### Обновления

По умолчанию altvOS автоматически проверяет наличие новых версий. Чтобы отключить проверку, откройте **Настройки → Система** и выключите **«Автопроверка обновлений altvOS»**. Для ручной проверки выберите **«Проверить обновления»** в том же разделе. Если доступна новая версия, центр обновления предложит скачать и установить её.

## Сообщество

Есть предложение, вопрос или нашли ошибку?

- [Группа в Telegram](https://t.me/altvOS)
- [Сообщить об ошибке на GitHub](https://github.com/glukhsergey/altvOS/issues)

В сообщении об ошибке укажите модель ТВ, версию Android, версию altvOS и шаги для воспроизведения. Это поможет учесть особенности конкретной прошивки.

## Лицензия

altvOS распространяется по лицензии [GNU General Public License v3.0](LICENSE).

## Отказ от ответственности

altvOS — независимый проект, не связанный с Apple Inc. или Google LLC и не спонсируемый и не одобренный ими. Apple, tvOS, Android и Android TV являются товарными знаками соответствующих правообладателей.

Программное обеспечение предоставляется «как есть», без гарантий. Ограничения ответственности, предусмотренные разделами 15 и 16 [лицензии GPL-3.0](LICENSE), применяются в пределах, допускаемых действующим законодательством.
