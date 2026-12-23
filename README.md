# slack-dm-cleaner-app

**English** | [한국어](README.ko.md)

A macOS menu bar app, written in Rust, that deletes the Slack direct messages and group DMs that you sent. Pick messages by hand or schedule automatic deletion.
A simple Python version is in a separate repository: [slack-dm-cleaner](https://github.com/thisbok/slack-dm-cleaner).

The app starts in English. You can switch to Korean in **Settings**.

## Install

```sh
./build.sh
cp -R dist/SlackDMCleaner.app /Applications/
open /Applications/SlackDMCleaner.app
```

Requires macOS 14.5 or later, Rust (cargo) 1.92 or later, and the Xcode Command Line Tools. Click the speech bubble icon in the menu bar and choose **Open** to show the window.
To start the app at login, add it to Login Items in System Settings.

Instructions for creating a Slack key are in the app's **Settings** window. You need a User OAuth Token (`xoxp-...`), not a bot token.

The app has no Apple Developer signature, so a copy built on one Mac may be blocked on another. Build it on the Mac where you will use it.

## Behavior

- Closing the window leaves the app running in the menu bar. Automatic deletion runs while the app is running.
- A run missed while the app was off or the Mac was asleep happens once, after the app starts or the Mac wakes.
- If automatic deletion is on, the app starts without showing its window. Open the app again to show it.
- A `!` next to the menu bar icon means the last automatic deletion had a problem.
- You cannot delete other people's messages, deletion cannot be undone, and attached files stay in Slack.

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

- Key: macOS Keychain (`slack-dm-cleaner`)
- `~/Library/Application Support/slack-dm-cleaner/`: account ID, message counts per conversation, the schedule (including conversation names), the last result and the chosen language. Message text is never stored.

The location and format match the Python version, so the key and schedule carry over. To avoid overlapping runs, **do not run both at the same time.**

## Development

```sh
cargo test                    # tests against a fake Slack server
cargo test -- --ignored       # checks a real HTTPS connection (needs internet)
cargo run --features demo     # runs the app with a fake Slack (never your key or the real Slack)
```

| File | Contents |
|---|---|
| `src/slack.rs` | API calls, retries, rate limit handling |
| `src/dm.rs` | Listing DMs, finding and deleting messages |
| `src/store.rs` | Keychain, files, schedule calculation |
| `src/app.rs` | Running jobs and automatic deletion |
| `src/main.rs` | Menu bar and window |
| `src/lang.rs`, `lang/` | Languages |
| `ui.html` | User interface |

### Adding a language

The code uses English text, and each language pack maps that text to a translation. Anything missing from a pack is shown in English.

1. Copy `lang/ko.json` to a new file such as `lang/ja.json` and translate the values. Keep names in braces, such as `{n}`, unchanged.
2. Add one line for it to `FILES` in `src/lang.rs`.
3. Run `cargo test`. It reports missing or unused text and changed names in braces.

## License

[MIT](LICENSE)
