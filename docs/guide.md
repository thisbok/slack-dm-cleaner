**English** | [한국어](guide.ko.md)

# Slack DM Cleaner user guide: how to delete your Slack DMs

The names and messages in the pictures are made up. To install the app, see the [README](../README.md#install).

1. [Connect Slack](#1-connect-slack)
2. [Find your messages](#2-find-your-messages)
3. [Delete messages](#3-delete-messages)
4. [Schedule automatic deletion](#4-schedule-automatic-deletion)
5. [Problems and answers](#5-problems-and-answers)

## 1. Connect Slack

The app needs a key that lets it read and delete your own direct messages. You do this once.

![Settings window with the Slack app text and the key field](images/en-key.png)

1. In the app, open **Settings** and expand **First time? Create a Slack app**.
2. Click **Slack app settings**. In your browser, choose **Create New App** > **From a manifest** and select your workspace.
3. Paste the text shown in the app over the text in Slack (choose the YAML tab), then create the app.
4. Click **Install to Workspace** and allow it. Some workspaces need an administrator's approval.
5. Open **OAuth & Permissions** and copy the **User OAuth Token**. It starts with `xoxp-`.
6. Paste it into **Slack key** in the app and click **Save**.

When it works, the top of the window shows `Connected as` with your name and workspace.

> Treat the key like a password. Anyone who has it can read your direct messages, delete the ones you sent, and send messages as you. The app keeps it in the macOS Keychain or Windows Credential Manager.

To use the app in Korean, change **Language** in the same window.

## 2. Find your messages

![Conversation list on the left and found messages on the right](images/en-main.png)

1. Select conversations on the left. You can search by name or show only 1:1 DMs, group DMs or deactivated accounts. **Select all shown** selects everything in the list.
2. To limit the search, set **From** and **To**, or choose a range such as **Older than 90 days**.
3. Click **Find my messages**. Searching does not delete anything.

After a search, the number of your messages appears under each name and is kept until the next search. If a search of all time finds none, the conversation is hidden. Clear **Hide conversations with 0 messages** to see it again.

## 3. Delete messages

**Every message found is selected at first.** Clear the ones you want to keep.

- Use the checkbox next to a name to select or clear a whole conversation.
- Type in **Search message text** to show only matching messages. The buttons next to it then select or clear just the matches. Messages you selected earlier stay selected even when they are not shown, so check the number on the **Delete** button.

![Confirmation window that asks for the number of messages](images/en-delete.png)

Click **Delete**, type the number of messages, and confirm. Slack allows about 50 deletions per minute, so 500 messages take about 10 minutes. **Stop** ends the task, but messages already deleted do not come back.

> Deleted messages cannot be recovered. Attached files stay in Slack, and you cannot delete messages from other people.

## 4. Schedule automatic deletion

![Auto-delete window with conversations, age, repeat and time](images/en-auto.png)

1. Select conversations on the left, then click **Auto-delete**.
2. Under **Which messages**, choose **Older messages** and a number of days, or **Messages by date** and the dates.
3. Set **Repeat** (once, every day or a day of the week) and **Run time**.
4. Click **Preview messages** to see what would be deleted now. This closes the window without saving, so open **Auto-delete** again to finish. If you were changing an existing schedule, enter the changes again.
5. Select the box that says you understand, then click **Turn on**.

The first run also deletes older messages that have built up, and runs do not ask for confirmation.

The app must be running at the scheduled time, but you can close its window. If the app was off or the computer was asleep, the missed run happens once afterward. To turn it off, use **Turn off auto-delete** in this window or in the app icon's menu.

## 5. Problems and answers

| Problem | What to do |
|---|---|
| I cannot find the window | Click the speech bubble icon. On macOS, then choose **Open**. On Windows, also look behind the `^` arrow on the taskbar |
| "This is not a user token" | You copied a bot token (`xoxb-`). Copy the **User OAuth Token** (`xoxp-`) |
| "Missing permissions" | Add the listed permissions to your Slack app under **OAuth & Permissions**, then reinstall it to the workspace |
| "Slack could not open these conversations" (`channel_not_found`) | Slack lists the conversation but does not let your key open it. The app skips it and still shows results from the others |
| A conversation is missing | Click **Refresh**, set the type to **All conversations**, and clear **Hide conversations with 0 messages** |
| A new version looks unchanged | Closing the window does not quit the app. Choose **Quit** in the icon's menu, then open the app again |
| The icon shows `!` or turns red | The last automatic deletion had a problem. Open **Auto-delete** to read the reason |
| I want to stop using the app | In **Settings**, choose **Delete saved key**. Then delete the app in Slack app settings so the key stops working |
