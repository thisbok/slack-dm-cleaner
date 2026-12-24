# Slack DM Cleaner: bulk delete your Slack messages in DMs

**English** | [한국어](README.ko.md)

**Slack DM Cleaner** is a free, open-source desktop app for **macOS and Windows** that deletes the Slack messages you sent in direct messages and group DMs. Slack itself only lets you delete messages one by one. This app finds them all, lets you review them, and deletes the ones you choose.

- **Bulk delete Slack DMs:** find your messages in many conversations at once, including thread replies
- **Delete by date:** all time, a date range, or messages older than 30 days, 90 days or 1 year
- **Auto-delete on a schedule:** once, every day or every week
- **DMs with deactivated accounts:** list and clean them up separately
- **Private:** runs on your computer and talks only to Slack. Your key stays in the macOS Keychain or Windows Credential Manager

The app starts in English. You can switch to Korean in **Settings**.

![Finding and choosing messages to delete (made-up data)](docs/images/en-main.png)

**[User guide with pictures](docs/guide.md)**: connect Slack, find and delete messages, schedule deletion, solve problems.

## Install

Download the file for your system from [Releases](https://github.com/thisbok/slack-dm-cleaner/releases).

| System | File | Install |
|---|---|---|
| macOS 14.5 or later (Apple silicon and Intel) | `SlackDMCleaner-macos.zip` | Unzip it and move the app to Applications |
| Windows 10 or 11 (64-bit) | `SlackDMCleaner-windows-x64.exe` | No installation. Put it in a folder of your choice and run it |

The files are not signed with a paid developer certificate, so the system warns you the first time:

- **macOS:** After the warning, choose **Open Anyway** in System Settings > Privacy & Security.
- **Windows:** If SmartScreen appears, choose **More info** > **Run anyway**.

Click the speech bubble icon to open the app: in the menu bar on macOS (then choose **Open**), or in the notification area of the taskbar on Windows. On Windows the icon may be behind the `^` arrow, and a right-click opens the menu.

On Windows the app needs the Microsoft Edge WebView2 Runtime. Windows 11 includes it, and so do most Windows 10 PCs. If it is missing, the app tells you where to get it.

To start the app at login, add it to Login Items in System Settings (macOS), or put a shortcut in the folder that opens with `Win+R` > `shell:startup` (Windows).

To create a Slack key, follow the [user guide](docs/guide.md#1-connect-slack). You need a User OAuth Token (`xoxp-...`), not a bot token.

## Behavior

- Closing the window leaves the app running in the menu bar or tray. Automatic deletion runs while the app is running.
- A run missed while the app was off or the computer was asleep happens once, after the app starts or the computer wakes.
- If automatic deletion is on, the app starts without showing its window. Open the app again to show it.
- A `!` next to the icon (macOS) or a red icon (Windows) means the last automatic deletion had a problem.
- Conversations where a search of all time found none of your messages are hidden from the list. Clear **Hide conversations with 0 messages** to show them.
- You cannot delete other people's messages, deletion cannot be undone, and attached files stay in Slack.

## Common questions

**How do I delete all my messages in a Slack DM?**
Select the conversation, leave the range at **All time**, click **Find my messages**, then **Delete**. See the [user guide](docs/guide.md) for each step.

**Does it delete messages for the other person too?**
Yes. A message you delete disappears from the conversation for everyone. You cannot delete messages that the other person sent.

**Can deleted Slack messages be recovered?**
Not with this app. Depending on your workspace's plan and retention settings, administrators may still have copies, for example in exports.

**Does it work in channels?**
No. It only handles direct messages and group DMs.

**Do I need to be a workspace admin?**
No, but some workspaces require an administrator to approve new Slack apps or do not allow members to delete messages.

## Performance and rate limits

Speed is set by [Slack's rate limits](https://docs.slack.dev/apis/web-api/rate-limits), not by this program or its language. Limits are counted per workspace, per app and per API method, in one-minute windows.

| Task | Slack limit | This program |
|---|---|---|
| Delete a message (`chat.delete`) | 50+ per minute | One every 1.2 s = **about 0.83 per second, at most 50 per minute** |
| Read messages (`conversations.history`) | 50+ per minute | Up to 200 per request, 4 conversations at a time |
| Read thread replies (`conversations.replies`) | 50+ per minute | At least one request per thread that may contain your reply |
| List DMs (`conversations.list`) | 20+ per minute | Up to 200 per request |
| Look up names (`users.info` / `users.list`) | 100+ / 20+ per minute | One by one (4 at a time) for up to 50 people, in bulk above that |

Minimum time to delete, calculated from the request interval:

| Messages | Time |
|---|---|
| 100 | about 2 minutes |
| 1,000 | about 20 minutes |
| 10,000 | about 3 hours 20 minutes |

- Messages are deleted one at a time. Slack has no API for deleting your DMs in bulk.
- When a limit is hit (HTTP 429), the program waits as long as Slack asks and then continues.
- Network and server errors are retried after 2, 4, 8 and 16 seconds. The fifth failure is reported as an error.
- Search time depends more on the number of threads than on the number of messages. Threads that certainly contain no reply of yours are skipped.
- These limits apply to an internal Slack app that you create yourself. Apps distributed outside your workspace without Marketplace approval can read messages only about once per minute, 15 at a time, so create your own app in your own workspace.

## Stored data

| | macOS | Windows |
|---|---|---|
| Key | Keychain (`slack-dm-cleaner`) | Credential Manager (`slack-dm-cleaner`) |
| Data folder | `~/Library/Application Support/slack-dm-cleaner/` | `%LOCALAPPDATA%\SlackDMCleaner\` |

The data folder holds the account ID, message counts per conversation, the schedule (including conversation names), the last result and the chosen language. Message text is never stored.

## Development

```sh
cargo test                    # tests against a fake Slack server
cargo test -- --ignored       # checks real HTTPS (needs internet) and the system key store
cargo run --features demo     # runs the app with a fake Slack (never your key or the real Slack)
./build.sh                    # macOS: builds dist/SlackDMCleaner.app
cargo build --release         # Windows: builds target\release\slack-dm-cleaner.exe
```

You need Rust 1.92 or later, plus the Xcode Command Line Tools (macOS) or the Visual Studio C++ Build Tools (Windows).

GitHub Actions tests and builds both systems on every pull request and every push to `main`. To release, push the commit to `main`, then push a tag such as `v0.1.0`. The files that the `main` build made for that commit are published to Releases, without building again.

| File | Contents |
|---|---|
| `src/slack.rs` | API calls, retries, rate limit handling |
| `src/dm.rs` | Listing DMs, finding and deleting messages |
| `src/store.rs` | Key, files, schedule calculation |
| `src/platform.rs` | Differences between macOS and Windows |
| `src/app.rs` | Running jobs and automatic deletion |
| `src/main.rs` | Menu bar, tray and window |
| `src/lang.rs`, `lang/` | Languages |
| `ui.html` | User interface |
| `tests/ui.js` | Test of the real window with a fake Slack |

### Adding a language

The code uses English text, and each language pack maps that text to a translation. Anything missing from a pack is shown in English.

1. Copy `lang/ko.json` to a new file such as `lang/ja.json` and translate the values. Keep names in braces, such as `{n}`, unchanged.
2. Add one line for it to `FILES` in `src/lang.rs`.
3. Run `cargo test`. It reports missing or unused text and changed names in braces.

## License

[MIT](LICENSE)
