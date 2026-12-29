# Receipt Bot

Discord bot which stores receipts posted in a channel in Google Drive, and lists them in a spreadsheet. It also posts a
monthly summary.

## Usage

Post a message with one file (of any type), and a text with name, amount and purpose on separate lines:

```
Kari Nordmann
349,50
Pizza til styremøtet
```

Semicolons work too: `Kari Nordmann; 349,50; Pizza til styremøtet`. Use the name `Klubben` for purchases made with the
club's card.

The bot reacts to the message with its status:

| Reaction | Meaning                                                                                        |
| -------- | ---------------------------------------------------------------------------------------------- |
| ✅       | Stored. Later edits to the message are ignored, so make corrections in the spreadsheet         |
| ❌       | Something is wrong with the message. The bot replies with what. When the text is edited, the bot deletes its reply and tries again |
| ⏳       | Waiting. Either storing failed, for example because Google was unavailable, or the bot needs to be [set up for a new year](#new-year). It is retried every 15 minutes |

Messages without files are ignored.

## Monthly summary

On the 1st of each month at 09:00 Norwegian time, or as soon as possible after that, the bot posts a summary with:

- The number of receipts in the previous month, and their total amount, including purchases by `Klubben`
- What has not been refunded, for each person. This is for the entire year, and includes all rows where `Refundert` is empty

Names are matched without regard to upper and lower case, but are otherwise used as written. `Kari` and `Kari N.` are two
different people. The summary also lists rows which were left out because the bot can't read them.

To get an updated version of the latest summary, delete it. The bot posts a new one within 15 minutes.

## Storage

The bot is set up for one year at a time, with a folder for the files and a spreadsheet for the list. Both are made
manually. The bot adds the column headers if the spreadsheet is empty.

The spreadsheet has these columns:

| Column           | Content                                                                                         |
| ---------------- | ----------------------------------------------------------------------------------------------- |
| `Opplastet dato` | The date the receipt was posted in Discord                                                      |
| `Betalingsdato`  | The date on the receipt itself. Empty until someone fills it in. Counts instead of `Opplastet dato` when present |
| `Beløp`          | The amount                                                                                      |
| `Navn`           | Who paid                                                                                        |
| `Formål`         | The purpose                                                                                     |
| `Bilag`          | Link to the file                                                                                |
| `Refundert`      | The date the person got their money back. Empty until someone fills it in. `N/A` for `Klubben`  |
| `Discord`        | Link to the message                                                                             |

Rows can be sorted and edited freely, but the bot depends on these things:

- The folder and the spreadsheet must not be deleted. They can be renamed and moved
- The columns must keep their order, and be in the first sheet

## New year

The bot only stores receipts when `RECEIPT_YEAR` is the current year in Norway. Otherwise it says so in the channel, and
new receipts get ⏳ and wait.

**Wait until the bot has posted the summary for December**, on January 1st at 09:00. It can't read the old spreadsheet
after the change. That summary is also the last reminder about receipts from the old year which are not refunded.

To set it up for the new year:

1. Log in to Google Drive with the account which owns the Apps Script. Create a folder for the new year's files, and an empty Google
   Sheets spreadsheet. Their names and locations don't matter to the bot. If another account creates them, share them with
   that account as _Editor_
2. Open each of them, and copy the ID from the address bar:
   - Folder: `https://drive.google.com/drive/folders/<ID>`
   - Spreadsheet: `https://docs.google.com/spreadsheets/d/<ID>/edit`
3. Update these in `.env` on the server:

   ```
   RECEIPT_YEAR=<the new year>
   GOOGLE_FOLDER_ID=<ID of the new folder>
   GOOGLE_SPREADSHEET_ID=<ID of the new spreadsheet>
   ```

4. Apply the changes from the directory with `docker-compose.yml`. `docker compose restart` is not enough, as it doesn't
   read `.env` again:

   ```bash
   docker compose up -d receipt-bot
   ```

5. Check that the bot started, with `docker compose logs receipt-bot`. It stops with an error if it can't use the folder
   or the spreadsheet

Waiting receipts are then stored automatically, if they are less than 32 days old. For older ones, edit the text in the
Discord message, and the bot tries again. All of them go in the new year's spreadsheet, including any from the end of
December which were not stored in time. Move those manually if needed.

## Which messages are handled

The bot has no database. It uses its own reactions to know what it has handled. At startup, and every 15 minutes, it
looks through the last 32 days for messages it missed. Messages from before the bot joined the server are never touched.

## Setup

### Discord

1. Create an application at https://discord.com/developers/applications
2. Under _Bot_, enable _Message Content Intent_, and get the token for `DISCORD_TOKEN`
3. Invite the bot with
   `https://discord.com/oauth2/authorize?client_id=<application ID>&scope=bot&permissions=68672`
   (View Channels, Send Messages, Read Message History, Add Reactions)
4. If the channel is private, add the bot to it
5. Enable _Developer Mode_ in Discord's advanced settings, right click the channel, and copy its ID for
   `DISCORD_CHANNEL_ID`

### Google

Receipts are stored by a small script, `apps-script/Code.gs`, which runs in Google Apps Script. The bot sends receipts to
it, together with a password. This way the bot itself has no access to the Google account.

1. Log in to https://script.google.com with **the account which should own the receipts**, and create a new project
2. Replace everything in the editor with the content of `apps-script/Code.gs`, and save
3. Make a long, random password, for example with `openssl rand -hex 32`
4. Under _Project Settings_ (the gear) → _Script properties_, add the property `PASSWORD` with the password as its value
5. Click _Deploy_ → _New deployment_, and select the type _Web app_. Set _Execute as_ to **Me**, and _Who has access_ to
   **Anyone** (not _Anyone with Google account_)
6. Click _Deploy_, and approve the access. Google may warn that the app is unverified. Continue via _Advanced_
7. Set `APPS_SCRIPT_URL` in `.env` to the web app URL, which ends with `/exec`, and `APPS_SCRIPT_PASSWORD` to the password
8. Create the folder and spreadsheet, and set the variables for them, as described in [New year](#new-year)

Anyone can reach the URL, so the password is what protects it. If it leaks, change it both in the script properties and in
`.env`. The script doesn't have to be deployed again for that.

#### Updating the script

When `apps-script/Code.gs` is changed, paste the new version into the editor and save. Then go to _Deploy_ → _Manage
deployments_, click the pencil, select _New version_, and click _Deploy_. Don't create a new deployment, as that gets a new
URL.

The bot decides which columns the spreadsheet has, so changing those doesn't require updating the script.

## Configuration

| Variable                      | Description                                                                                  |
| ----------------------------- | -------------------------------------------------------------------------------------------- |
| `DISCORD_TOKEN`               | **SECRET** Discord bot token                                                                 |
| `DISCORD_CHANNEL_ID`          | ID of the channel to listen to                                                               |
| `APPS_SCRIPT_URL`             | URL of the Apps Script web app                                                               |
| `APPS_SCRIPT_PASSWORD`        | **SECRET** The password in the script's properties                                           |
| `RECEIPT_YEAR`                | The year the folder and spreadsheet are for                                                  |
| `GOOGLE_FOLDER_ID`            | ID of the folder to upload files to                                                          |
| `GOOGLE_SPREADSHEET_ID`       | ID of the spreadsheet to list the receipts in                                                |

## Development

Use a separate Discord server or channel, and a separate folder and spreadsheet. Two bots listening to the same channel would store every receipt twice.

To try the bot without Google, use the `dry-run` command. It only needs the Discord variables and
`RECEIPT_YEAR`. It replies and reacts in
Discord as normal, but prints what it would have stored instead of storing it. Messages it marks with ✅ are skipped by
later runs, including real ones, so don't dry-run in the real channel. There are no monthly summaries in a dry run.

To see the summary for the current month so far, use the `summary` command. It reads the real spreadsheet, but prints the
summary instead of posting it. It doesn't use Discord.

```bash
cargo test
docker compose -f docker-compose.dev.yml run --rm --build receipt-bot dry-run # From the root directory
docker compose -f docker-compose.dev.yml run --rm --build receipt-bot summary # From the root directory
docker compose -f docker-compose.dev.yml --profile receipt-bot up --build receipt-bot # From the root directory
```
