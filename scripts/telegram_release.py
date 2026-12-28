"""Announce a published stable release in the altvOS Telegram group."""

import html
import http.client
import json
import os
from pathlib import Path
import re

GROUP = "@altvOS"


def _clean_items(text, max_utf16_bytes=3400):
    items = []
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "Full Changelog" in line:
            continue
        if re.search(r"(?i)\bassets\b|\.apk\b|/releases/download/|скача(ть|йте) APK", line):
            continue
        line = re.sub(r"^[-*+]\s+", "", line)
        line = re.sub(r"\[([^]]+)\]\([^)]+\)", r"\1", line)
        line = re.sub(r"https?://\S+", "", line).replace("**", "").replace("`", "").strip()
        if line:
            items.append("• " + line)
    result = "\n".join(items)
    if len(result.encode("utf-16-le")) > max_utf16_bytes:
        result = result.encode("utf-16-le")[:max_utf16_bytes].decode("utf-16-le", "ignore").rstrip() + "…"
    return html.escape(result, quote=False)


def section_changes(body, heading, fallback_all=False):
    # Bilingual notes in docs/releases put installation instructions after each list.
    pattern = rf"(?im)^#{{1,6}}\s+{re.escape(heading)}[ \t:]*\r?$"
    sections = re.split(pattern, body or "", maxsplit=1)
    if len(sections) > 1:
        text = re.split(r"(?m)^#{1,6} ", sections[1], maxsplit=1)[0]
        return _clean_items(text)
    if fallback_all:
        return _clean_items(body or "")
    return ""


def changes(body):
    return section_changes(body, "Что нового", fallback_all=True)


def announcement(release):
    tag = release["tag_name"]
    if not re.fullmatch(r"v[0-9]{1,9}(?:\.[0-9]{1,9}){2}", tag):
        raise SystemExit("Expected a stable vX.Y.Z tag")
    url = f"https://github.com/glukhsergey/altvOS/releases/tag/{tag}"
    if release["html_url"] != url:
        raise SystemExit("Unexpected GitHub release URL")
    body = release.get("body") or ""
    notes_ru = section_changes(body, "Что нового")
    notes_en = section_changes(body, "What's new")
    notes_file = Path("docs/releases") / f"{tag}.md"
    if (not notes_ru or not notes_en) and notes_file.is_file():
        file_body = notes_file.read_text()
        if not notes_ru:
            notes_ru = section_changes(file_body, "Что нового")
        if not notes_en:
            notes_en = section_changes(file_body, "What's new")
    if not notes_ru and not notes_en:
        notes_ru = _clean_items(body)

    version = tag[1:]
    ru_parts = [f"🚀 <b>Вышла altvOS {version}!</b>"]
    if notes_ru:
        ru_parts.append("<b>Что нового</b>\n" + notes_ru)
    ru_parts.append("Чтобы обновиться, откройте <b>Настройки → Система → Обновление ПО</b>.")

    en_parts = [f"🚀 <b>altvOS {version} is out!</b>"]
    if notes_en:
        en_parts.append("<b>What's new</b>\n" + notes_en)
    en_parts.append("To update, open <b>Settings → System → Software Updates</b>.")

    blocks = ["\n\n".join(ru_parts)]
    if notes_en or not notes_ru:
        blocks.append("———")
        blocks.append("\n\n".join(en_parts))
    blocks.append(f'🔗 <a href="{url}">Подробнее о релизе / Release notes</a>')
    return "\n\n".join(blocks)


def telegram(method, **params):
    token = os.environ.get("TELEGRAM_BOT_TOKEN", "").strip()
    if not token:
        raise SystemExit("Set the TELEGRAM_BOT_TOKEN Actions secret")
    conn = http.client.HTTPSConnection("api.telegram.org", timeout=20)
    try:
        conn.request("POST", f"/bot{token}/{method}", json.dumps(params),
                     {"Content-Type": "application/json"})
        response = conn.getresponse()
        data = json.load(response)
        if not data.get("ok"):
            raise SystemExit(f"Telegram {method} failed (HTTP {response.status})")
        return data["result"]
    except (OSError, ValueError, http.client.HTTPException, KeyError):
        # Never log a request URL containing the bot token or retry an uncertain send.
        raise SystemExit(f"Telegram {method} could not be verified") from None
    finally:
        conn.close()


def main():
    event = os.environ["GITHUB_EVENT_NAME"]
    if event == "workflow_dispatch":
        release = json.loads((Path(os.environ["RUNNER_TEMP"]) / "preview.json").read_text())
    elif event == "release":
        payload = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
        if payload["action"] != "published":
            return
        release = payload["release"]
    else:
        return
    if release["draft"] or release["prerelease"]:
        return
    text = announcement(release)
    chat = telegram("getChat", chat_id=GROUP)
    if chat["type"] not in ("supergroup", "channel") or chat.get("username", "").lower() != GROUP[1:].lower():
        raise SystemExit("Unexpected Telegram destination")
    bot = telegram("getMe")
    member = telegram("getChatMember", chat_id=chat["id"], user_id=bot["id"])
    status = member["status"]
    if status in ("left", "kicked") or (status == "restricted" and not member.get("can_send_messages")):
        raise SystemExit("Bot cannot post in the group")
    if chat["type"] == "channel" and not member.get("can_post_messages"):
        raise SystemExit("Bot cannot post in the channel")
    if status == "member" and not chat.get("permissions", {}).get("can_send_messages", True):
        raise SystemExit("Group members cannot post")
    if event == "workflow_dispatch":
        print(f"Preview for {GROUP} (no message sent)\n{text}")
        return
    message = telegram("sendMessage", chat_id=chat["id"], text=text, parse_mode="HTML",
                       link_preview_options={"is_disabled": True})
    print(f"Posted message {message['message_id']} to {GROUP}")


if __name__ == "__main__":
    main()
