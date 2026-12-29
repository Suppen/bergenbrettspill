/**
 * Receives receipts from the receipt bot, and stores them in Google Drive. Also lets the bot read the list of receipts.
 *
 * This runs in Google Apps Script, not on our server. See receipt-bot/README.md for how to install and update it.
 * The password is in the script property PASSWORD, so it is never part of the code.
 */

function doPost(event) {
  try {
    const request = JSON.parse(event.postData.contents);

    const password = PropertiesService.getScriptProperties().getProperty("PASSWORD");
    if (!password) throw new Error("The script property PASSWORD is not set");
    if (request.password !== password) throw new Error("Wrong password");

    const folder = DriveApp.getFolderById(request.folderId);
    const spreadsheet = SpreadsheetApp.openById(request.spreadsheetId);
    const sheet = spreadsheet.getSheets()[0];

    if (request.receipt) store(folder, sheet, request.receipt);
    if (request.wantsRows) return respond({ ok: true, rows: readRows(sheet, spreadsheet.getSpreadsheetTimeZone()) });

    // With neither, the bot only wants to know if the configuration works
    return respond({ ok: true });
  } catch (error) {
    return respond({ ok: false, error: String(error) });
  }
}

function respond(response) {
  return ContentService.createTextOutput(JSON.stringify(response)).setMimeType(ContentService.MimeType.JSON);
}

/** Returns the values of all cells, with dates as text like "2027-01-31" */
function readRows(sheet, timeZone) {
  return sheet
    .getDataRange()
    .getValues()
    .map((row) =>
      row.map((value) => (value instanceof Date ? Utilities.formatDate(value, timeZone, "yyyy-MM-dd") : value)),
    );
}

/** Stores a receipt. Does nothing if it's already stored, so the bot can safely try again if it's unsure. */
function store(folder, sheet, receipt) {
  const lock = LockService.getScriptLock();
  lock.waitLock(30000);
  try {
    const isStored = sheet.createTextFinder(receipt.messageLink).matchEntireCell(true).findNext() !== null;
    if (isStored) return;

    const file = findFile(folder, receipt) || createFile(folder, receipt);

    if (sheet.getLastRow() === 0) {
      sheet.getRange(1, 1, 1, receipt.headers.length).setValues([receipt.headers]).setFontWeight("bold");
      sheet.setFrozenRows(1);
    }

    const row = sheet.getLastRow() + 1;
    if (row > sheet.getMaxRows()) sheet.insertRowAfter(sheet.getMaxRows());
    receipt.cells.forEach((cell, index) => writeCell(sheet.getRange(row, index + 1), cell, file.getUrl()));

    SpreadsheetApp.flush();
  } finally {
    lock.releaseLock();
  }
}

/** Finds the file from an earlier attempt which failed before the row was added */
function findFile(folder, receipt) {
  const files = folder.getFilesByName(receipt.file.name);
  while (files.hasNext()) {
    const file = files.next();
    if (file.getDescription() === receipt.messageLink) return file;
  }
  return null;
}

function createFile(folder, receipt) {
  const content = Utilities.base64Decode(receipt.file.content);
  const blob = Utilities.newBlob(content, receipt.file.contentType, receipt.file.name);
  return folder.createFile(blob).setDescription(receipt.messageLink);
}

function writeCell(range, cell, fileUrl) {
  switch (cell.type) {
    case "date":
      // Dates are numbers in spreadsheets: days since 1899-12-30. Date objects could be shifted by time zones
      if (cell.value) range.setValue(Date.parse(cell.value) / 86400000 + 25569);
      range.setNumberFormat("yyyy-mm-dd");
      break;
    case "amount":
      range.setValue(cell.value).setNumberFormat("#,##0.00");
      break;
    case "text":
      writeText(range, cell.value, null);
      break;
    case "link":
      writeText(range, cell.value, cell.value);
      break;
    case "file":
      writeText(range, fileUrl, fileUrl);
      break;
    default:
      throw new Error("Unknown cell type: " + cell.type);
  }
}

/** Writes text as is. With setValue, text like "=1+1" or "1/2" would become a formula or a date. */
function writeText(range, text, linkUrl) {
  const richText = SpreadsheetApp.newRichTextValue().setText(text);
  if (linkUrl) richText.setLinkUrl(linkUrl);
  range.setNumberFormat("@").setRichTextValue(richText.build());
}
