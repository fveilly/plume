# User guide

This guide covers the desktop app. The [command-line reference](cli.md) covers the `plume` command, which works on the same projects.

- [First steps](#first-steps)
- [Write](#write)
- [Bring a book in, take it out](#bring-a-book-in-take-it-out)
- [Write several volumes](#write-several-volumes)
- [Use an AI assistant](#use-an-ai-assistant)
- [Story Bible](#story-bible)
- [Timeline and character state](#timeline-and-character-state)
- [Change something across the book](#change-something-across-the-book)
- [Translate](#translate)
- [Report a problem](#report-a-problem)

## First steps

1. Choose **New project**, the language of the book, then an empty folder. A project is a folder of Markdown files that you can read without Plume.
2. Click **New chapter…** and write, or click **Import** to bring in a Word document, an EPUB, a PDF or Markdown files. Plume works on a copy: your original file does not change.
3. Write. Edits are saved after a short pause, and **Ctrl+S** saves at once. Plume keeps every saved version of a chapter.

Plume is young. Keep a copy of your book elsewhere, and do not make Plume the only place where a text exists.

Select a chapter to edit it. The short lines to the left of the text lead to its scenes. The interface is in English, French and Spanish.

## Write

### Views

The menu is behind the icon with three lines at the top left, and **F10** opens it too. **File → Settings** below means the entry **Settings** of its menu **File**. To see the menu at the top of the window all the time, turn on **Always show the menu bar** in **File → Settings → General**. On macOS it stays at the top of the screen.

Use **Write** or **Preview** to give the current page the full writing area, or choose **Split** to put the writer and live Markdown preview side by side. In a narrow window, the tools show their icon, and their name under the mouse. Scrolling either sheet follows the same passage in the other by default. **File → Settings**, or the gear at the top right, lets you turn off scroll sync.

The preview supports headings, formatting, tables, lists, and local PNG, JPEG, GIF, and WebP files linked from the manuscript. Remote images appear as their text descriptions.

Use **Edit → Find in Manuscript** to search the open chapter or scene. **View → Focus Mode**, **F11** or the four corners at the top right of the page hide the chapter tree and any open inspector. The same button or **F11** brings them back. Plume opens in **Manual** mode by default. Write, edit, translate, maintain the Story Bible and review structural changes by hand.

### Chapters and scenes

The sidebar shows the chapters in their order, and the number of words of the volume. The **+** beside these numbers adds a chapter, a scene in the open chapter, or files. Press **↑** and **↓** to go through the chapters, and **Enter** to open one.

To the left of the text, a short line stands for each scene of the chapter. The lines are longer near the place you are reading, and the darkest is the scene you are in. Point at a line to see the name of the scene, how it begins and its number of words, and click it to go there. Press on the lines and drag up or down to move fast through the chapter. The eye shows only that scene, and brings the whole chapter back. The trash can deletes the scene after a confirmation. With the keyboard, **↑** and **↓** go from line to line and **Tab** reaches the eye and the trash can. A chapter with a single scene has no lines. **Settings → Writing → Show the scenes beside the text** hides them for every chapter.

Drag the edge of the sidebar to change its width, or select the edge and press **←** and **→**. A double-click brings the first width back. The button beside the logo hides the sidebar and shows it again. In Assisted, the sidebar makes room for the assistant in windows narrower than 1,500 pixels. The same button brings it back there, and Plume remembers that choice apart.

Right-click a chapter and choose **Add scene…** to add a scene at its end. The **+** in the sidebar and **File → Add scene…** insert after the scene you are editing, or at the end of the open chapter. Give the scene a heading, enter opening prose, or start with a numbered heading and edit it immediately.

Drag a chapter in the sidebar to change its place in the volume, or press **Alt+↑** and **Alt+↓** while it is selected there. Its file keeps its name.

Right-click a chapter in the sidebar, or the line of a scene, to rename or delete it. Deleting a scene creates a chapter revision and keeps the previous text in its history. Deleting a chapter archives its Markdown file under `.narrative/archived-chapters` and keeps its revision history.

Right-click a chapter or scene for its rename and statistics commands, or select it and press **F2**. A chapter rename changes its Markdown filename. A scene rename saves a title that Plume shows in place of its number.

When the file of a chapter opens with a title, such as `# The lamp`, the page does not show it, because the sidebar already names the chapter. The title stays in the file and goes into the exported book. **Rename** shows it under **Title in the exported book**, where you can change it or take it out. The page of a scene also leaves out the empty lines around it. The whole chapter shows them, with the marks between the scenes.

To take the whole text of a chapter to another program, right-click it and choose **Copy the chapter**. The text is copied as Markdown, with its title and what you have just typed.

### Earlier versions of a chapter

Right-click a chapter in the sidebar and choose **Earlier versions of the chapter…**, also in the **File** menu. The versions are listed by day. Plume shows one for each time you stopped writing for ten minutes, one for each half hour of writing without a stop, and the text just before a proposal was accepted, a passage was removed or another version came back.

Select a version to compare it with the text now. **Bring this version back** makes it the text of the whole chapter again. The text it replaces joins the list, so you can always return to it. To take back only a passage, select it on the left and copy it, or choose **Copy this text**.

### Formatting and footnotes

The button with two arrows beside Focus sets how wide the text runs: **Compact**, **Standard**, **Comfortable**, **Wide** or **Full width**. The width follows the size of the text and never changes the manuscript. Split keeps a width of its own. Both are also under **File → Settings → Writing**.

Use **Format** for headings, lists, links, images, quotes, code, dividers, and tables. The right-click menu also offers bold and italic. **Ctrl+B** toggles bold, **Ctrl+I** toggles italic, **Ctrl+E** adds inline code, and **Ctrl+K** inserts a link. The **Edit** menu lists Undo and Redo with their keyboard shortcuts. **Tab** inserts spaces and **Shift+Tab** outdents. Press **Escape**, then **Tab**, to move focus out of a text area.

Use **Format → Add footnote** or the manuscript’s right-click menu to insert a reference at the cursor or after the selected text. Plume adds a Markdown definition to the end of the chapter or scene you’re editing. In Write and Assisted, **Footnotes** opens a collapsible list that jumps to the note body. **Revise with AI** attaches that body to the chat as a normal selection. In Preview, use a numbered reference to open the notes at the bottom, or toggle the **Footnotes** section directly.

### Status bar and statistics

The status bar shows the manuscript save state and live word counts for the book and the open chapter or scene. Click the book count to compare chapter lengths, or the chapter count for the statistics of the open chapter. Select a chapter to compare its scenes, filter by title or by a range in the histogram, sort by length, and open a scene from the results. The **View** menu also opens these statistics.

With assisted writing on, the status bar also shows whether the AI connection is ready, with its provider and models. Click it to see which model does which task, the other models the local server has loaded, and a button to the AI settings. Plume asks the local server for its model list, when a project opens and then about every 20 seconds, and reads the saved ChatGPT sign-in. This check never runs a model, and never contacts the metered API.

When Git is installed and the manuscript belongs to a repository, the status bar shows its branch and the number of changed Markdown chapters. Click the Git status to browse those chapters in the Manuscript workspace. Added and deleted chapters use one column. Escape returns to the previous writing position.

### Notebook

The notebook keeps what you want to remember about the book: an idea, an intention, a doubt, something to do. It works with the AI off, and its notes are never part of the text, the statistics or the exported book.

**An idea.** Press **Ctrl+Alt+N** in any view (**⌘Option+N** on macOS), write, and press **Ctrl+Enter**. Your cursor, your selection and your place in the text do not move. An idea is always free, whatever is selected, and waits under **To sort**. The window is small and grows with your text. The arrows open the same note in the notebook, ready to go on. **Escape**, or a click outside, closes an empty window, and otherwise asks what becomes of the text.

**An annotation.** Press **Ctrl+Alt+M** (**⌘Option+M** on macOS) to write about the selected words, or about the sentence of the cursor. The window opens beside the passage, which stays lit. **This passage**, at the bottom, can become this scene, this chapter, this book or a free note. A passage stays within one scene. For a longer selection, the note is about the chapter.

Both windows ask for nothing but the text. The title, the kind, the folder, the tags and the AI setting are in the notebook, and editing a note here leaves them as they are.

**Notes**, above the text, opens them beside it. **Here** sorts them from the nearest: this passage, this scene, this chapter, then the book. **All** and **To do** show the others. Search without minding accents. The pencil of a note edits it, and its **…** menu holds the rest.

A small mark stands beside the lines that have a note. Point at it to read the note, with a pencil to edit it and a bin to put it in the bin. Click it to edit the note beside its passage. When several notes share a mark, click the one you want. While the notes are open beside the text, the mark shows its note there instead. **Go to the passage** does the reverse. Notes that are free, or about a whole scene, chapter or book, have no mark.

A note follows its passage when you edit the text, rename the chapter or move it. It stays on a sentence that you reword, as long as the text just before and after it is the same. When the passage became another one, or when the same words stand in several places, Plume does not guess: the note goes under **To do**, shows the possible places, and waits for you. Go to the right place, then choose **Attach to the selection**, or turn it into a free note.

#### Write in the notebook

The **Notebook** tab, beside **Manuscript**, is a place for long notes: a plan, research, a scene you are not sure of. It works before the first chapter exists. Plume comes back to the note you left, and **Back to the manuscript** returns to your line.

- **Writing.** The text is Markdown, with a title if you want one. It saves itself after a short pause. The eye shows it formatted, **Ctrl+F** finds words in it, and **F11** leaves only the page. A note holds up to 512 KB, about 80,000 words.
- **Lists.** **To sort** has the free notes that are in no folder. **Recent**, **Favorites**, **To do**, **All notes** and **Notes on the manuscript** show the others. In a saga, a list can keep one volume.
- **Folders and tags.** The **+** beside **Folders** makes one. **Put in a folder…**, in the menu of a note, moves the note, and the right-click menu of a folder renames it, moves it or removes it. Removing a folder deletes no note: they go to the folder above.
- **Properties** hold the folder, the tags, the kind, what the note is about, its AI setting and its links to other notes, to pages of the Story Bible and to documents. They also show the notes that lead here, and **Related notes** of the same place or with the same words. Plume finds these on your computer, without a model.
- **Earlier texts.** Plume keeps one from time to time while you write, and before a large cut. Bringing one back keeps the present text too, and never changes the AI setting of the note.
- **Variants.** **Try another version** makes a second note beside the first, and **Compare** shows both. Neither replaces the other.
- **Bin.** A note comes back from it with its folder and its links. **Delete for good…** cannot be undone.
- **References** are documents you read for the book: Markdown, text, PDF or Word. Plume keeps a copy that it never changes. **Work on a copy** makes a note of the text, private for the AI until you decide otherwise.

If a text could not be saved, or if Plume stopped while you were writing, it is under **Recovered texts**. If a note changed somewhere else, Plume replaces nothing and lets you keep both.

#### From a note to the book

Nothing in the notebook goes in the book by itself. In the menu of a note, **Put in the book…** asks where: at the cursor, at the end of a chapter, in a new scene or in a new chapter. It shows the exact result before you confirm, and starts again if the chapter changed meanwhile. Select words first to use only those. **Ctrl+Z** takes the text back. To undo a new scene, delete it. The note stays as it was.

**Propose to the Story Bible…** opens a new page with the text. It is part of the Story Bible only once you save it there.

**File → Export the notebook…** writes the notes to a Markdown file. When some are private for the AI or hold a reveal, Plume says how many and lets you leave them out. The bin, the recovered texts and the earlier texts are never in it.

To use notes with the assistant, see [Attach notes to a request](#attach-notes-to-a-request).

### Spelling

Right-click a marked word to see spelling suggestions or add it to the manuscript dictionary. Approved Story Bible names and aliases are accepted automatically. Plume uses the installed spelling dictionary for the manuscript language on Windows and macOS. On Linux it uses Enchant 2 with an installed language dictionary, such as `libenchant-2-2` and `hunspell-fr-classical` for French on Debian or Ubuntu.

### Settings

Open **File → Settings → General** to choose English, French, Spanish, or the system language for the interface. The menus, every screen and the messages about errors follow it. Text written by a model, a server or the system keeps its own language. Set the language of the manuscript in **File → Manuscript properties**. The **Writing** tab offers the optional formatting toolbar and line numbers. Plume saves editor preferences in `editor-settings.json`, whose path appears in the dialog.

The welcome screen lists the projects you've opened most recently. Select a project to reopen it, or use **Show all** to see up to 12 entries. If a folder moves, use **Open Project** to select its new location.

### Update Plume

On its first start, the installed app asks whether it may look for new versions. Say yes, and it looks each time it starts, then once a day while it stays open. **File → Settings → General** changes your answer, and **Help → Check for updates…** looks at once.

When there is a new version, a button at the bottom of the window says so. Click it to see what changed, then click **Update**. Plume downloads the new version, checks that it is genuine, saves your work, closes, and opens your project again. Nothing is installed before you click, and you can cancel the download. On Linux, the system asks for your password before it installs the package.

A Plume that you built from the source does not update itself.

### Uninstall Plume

In Windows, open **Settings → Apps → Installed apps**, find **Plume Narrative Studio** and choose **Uninstall**. Your books stay where they are. Your settings and sign-ins stay too, unless you tick the box that deletes the data of the app.

On Linux, run `sudo apt remove plume-narrative-studio`. Your books, settings and sign-ins stay where they are.

### Create a theme

Open **Settings → Appearance → Open themes folder**. Save a UTF-8 CSS file such as `Ink.css` directly in that folder, then select **Ink** under **Theme**. The dropdown updates while Appearance is open. Custom themes use system colors for any settings they leave unspecified. The folder contains a `README.md` with these instructions.

```css
:scope {
  --paper: #202128;
  --canvas: #24252d;
  --panel: #292b34;
  --ink: #e8ebf3;
  --muted: #afb6c8;
  --line: #3c4151;
}
```

Plume reads these declarations in the workspace, navigation, and status bar. Share the CSS file to let another writer install the same theme in their folder.

### Check prose as you write

Plume checks prose locally after a short pause. Hover or click an underline to see the issue, compare a correction, and decide whether to apply it, keep the wording, or dismiss the occurrence. **View → Diagnostics** (**Ctrl+Shift+M**) opens the live list for a scene, chapter or manuscript. Use **Revision** to show suggestions in the manuscript and **F8** or **Shift+F8** to move between filtered findings. Focus mode hides the pane and underlines while local checks continue.

The initial rules detect consecutive and nearby repetitions, repeated spaces, French punctuation spacing, words you flag, and unusually long sentences or paragraphs. Set the delay or turn continuous checks off in **File → Settings → Writing**. Open **Rules and vocabulary** in Diagnostics to configure review words, allow fictional vocabulary and disable individual rules for the manuscript or current chapter. Chapter and manuscript views show analysis coverage as the remaining chapters are checked. [Architecture and test evidence](design-notes.md#continuous-narrative-diagnostics)

For a direct replacement or a caret insertion, choose **Tools → Edit Selection Directly**. Plume includes unsaved typing in the pinned buffer. [Range edit and undo behavior](design-notes.md#pinned-range-edits)

## Bring a book in, take it out

### Import

Select **+** in the sidebar and **Import**, **Import files…** or **Import folders…** in the window of the volumes, or drop files and folders on the Plume window. Plume tells what they are:

- **A Word document, an EPUB or a PDF** becomes a new volume or goes on after the chapters of one you have. Plume shows the chapters it found before it writes them, and **Put the chapters** says where they go. It suggests the end of the open volume for a single chapter, or when the first one is not chapter 1. Clear those that are not part of the story, such as a title page or a license, and change their titles. Open a chapter to see its paragraphs, split it, or join it to the one before. Pictures are left out. A file protected by DRM cannot be read. The new volume has no Story Bible pages until you analyze it. [EPUB rules](design-notes.md#importing-an-epub)
- **Plume books** are copied after your volumes. Choose their folders, the folder that holds them, or their `narrative.toml` files.
- **Markdown files**, or a folder of them, become chapters of the open volume.

The original files and folders do not change.

In a Word document (`.docx`), the chapters come from the headings. Without the styles of headings, Plume looks for lines such as "Chapter 1", and for titles that start a page or stand out by their size. Tracked changes are taken as accepted, and comments stay in the file. A document in the old `.doc` format has to be saved as `.docx` first.

If you keep one Word document for each chapter, pick them all at once, or pick their folder. They become the chapters of one volume, in the order of the file names: chapter 2 comes before chapter 10, IX before X, and a prologue first. Use the arrows beside a chapter to move it before the import. A chapter takes the title written in its document, or else the name of the file. You can add the next chapters later in the same way. [Word rules](design-notes.md#importing-a-word-document)

A PDF only says where each letter stands on the page. Plume works out the paragraphs, the chapters and the words cut at the end of a line, and leaves out page numbers and running titles. Read the text again after the import: a paragraph can be joined to the one before, and a hyphen can be missing. A scan without text, a PDF with a password and one that does not name its letters are refused. [PDF rules](design-notes.md#importing-a-pdf)

### Join the pages of Plume books

Pages about the same person, place or object are joined. Plume asks only where several pages could be meant. Open **Pages joined** to check the others, separate those that only share a name, or join two pages with different names. The translations, conversations, councils and spending of an imported book stay in its folder. [Import rules](design-notes.md#importing-existing-books)

### Export to Word

**File → Export to Word…** asks whether to include the titles of the chapters and the marks between the scenes, then writes a volume, or all of them, as one `.docx` file for a reader, an editor or a publisher. It has a title page, each chapter on a new page with its title as a heading, and page numbers. Italics, bold, scene breaks, footnotes, lists, tables and links are kept. Pictures are left out, and Plume says how many. The project does not change, and changes made in the Word file do not come back by themselves. [Word rules](design-notes.md#exporting-to-word)

### Export to EPUB

**File → Export to EPUB…** asks the same, then writes a volume, or all of them, as one `.epub` file for an e-reader, a phone or a tablet. It has a title page, a table of contents, and each chapter on a new page. The reader chooses the font and the size. Footnotes stand after their chapter, and many readers show them in place. Pictures that a chapter links to come along when Plume finds them beside the chapters, up to 4 MB each, and it says how many it left out.

The file has no cover and no author name yet. Export again after you change the book: most readers then put the new version in the place of the old one. [EPUB rules](design-notes.md#exporting-to-epub)

## Write several volumes

A project holds one book, and can hold more. Choose **File → Manage volumes…** to add an empty one or [import](#import) books you already have. All volumes share one Story Bible and one timeline. Each keeps its own chapters, numbered from 1, with its own statistics and history.

From the second volume on, a menu under the project name shows the open volume. Select it to go to another one: the list below shows only its chapters, and Plume returns to the chapter you left there. **Manage volumes…** in the same menu opens the list of volumes with their chapters and words. Edit a title there to rename a volume, and drag a volume or use its arrows to move it.

- The assistant works in the volume of the open chapter and can look up the others.
- The timeline shows the events of all volumes. Drag an event to place it anywhere in the saga. If a volume takes place before one that is read earlier, such as a prequel, move it under **When each volume takes place** in that window or on the timeline. The reading order stays the same, and character sheets follow the story.

Each volume has a folder under `manuscript`, which keeps its name when you change the title. When you add the second volume, Plume moves the chapters of the first into a folder of their own. Their text does not change, but Git and file synchronization show moved files, and earlier versions of Plume can no longer open the project. In the command line, `--saga-book 2` selects a volume. [Saga rules](design-notes.md#books-of-a-saga)

## Use an AI assistant

Plume writes, checks and translates without AI. When you want an assistant, open **File → Settings → Assistance** and set **Writing mode** to **AI-assisted**. Then add one or more providers with the **+** beside **AI providers**:

- **ChatGPT plan** uses your ChatGPT Plus or Pro plan through OpenAI's own sign-in, in your browser. Plume never switches to metered billing when the plan is unavailable.
- **Local server** talks to an OpenAI-compatible server on this computer, such as llama.cpp. Plume accepts only addresses of this computer. If the server needs an API key, paste it under **API key**: Plume keeps it on this computer and shows only its last four characters. Plume lists the models that the server has loaded and reads the size of their context window when the server gives it.
- **OpenAI Responses** is the metered API. Start Plume with `OPENAI_API_KEY` in its environment. Each metered request asks for your approval first.
- **Local simulation** answers with made-up replies, to try the screens without a model.

Under **Models**, choose the default model and, if you want, another one for a kind of task: rewrites, reviews, questions or Story Bible pages. The reasoning effort can be set for each task too.

What leaves your computer is described in [Privacy](privacy.md).

### Ask, rewrite and review

Choose **Assisted** or press **Ctrl+4** (**⌘4** on macOS). The assistant stands beside the manuscript, with its prompt at the bottom. Drag the line between them to change its width, or select the line and press **←** and **→**. A double-click or **Enter** brings the automatic width back. In a narrow window, the assistant moves under the manuscript. An empty conversation offers three ways to begin: **Review the chapter** and **Discuss the manuscript** write the start of a message for you to complete and send, and **Check the consistency** opens the choice of scenes to check. A dot on **Assisted** means that an answer came while you were elsewhere. Ask a question about the book, or select a passage and say what to change. Press **Shift+Enter** for a new line. A proposal appears as a diff: accept or reject it, or refine it with another message. Nothing enters the manuscript before you accept it. When a proposal is too long for the chat, **Review changes** shows it in the manuscript first.

You can also select a passage, write your own version of it in the chat and ask whether it is good. The reply gives an opinion and your version, corrected if it has a mistake. **Preview my draft** and **Preview correction** show what would change in the manuscript: accept or reject it there, or close the preview with **×** and decide later. If you change the chapter in the meantime, select the passage to replace and compare again.

With AI on, select text in any mode except Preview and press **Ctrl+Space**, or right-click and choose **Revise passage**. In Write and Split, the prompt opens under the text, in Focus too, and **Escape** closes it and keeps what you typed. To add text at the cursor, right-click and choose **Insert here** or press **Ctrl+Alt+I**. Enter an instruction in the rewrite chat and send it. Metered requests ask for separate approval. Compare the proposal with the original, refine it with a follow-up, or apply it to the manuscript.

These commands choose an action directly. **/help** lists them in the app.

| Command | What it does |
|---|---|
| `/ask` | Answers a question about the book |
| `/rewrite` | Rewrites the selection or the scene as you say |
| `/opinion` | Says what it thinks of your own version of the selection, and proposes one |
| `/create scene`, `/create chapter` | Drafts a new scene or chapter |
| `/review`, `/compare` | Reviews the selection, scene or chapter, and compares two reviews |
| `/council` | Has several roles review it and discuss what matters |
| `/check` | Compares a scene, a chapter or the book with the Story Bible |
| `/summarize` | Summarizes the chapters, for later questions |

When text is selected in the manuscript, **Selection** appears beside the prompt: your message is about that passage. Click its × to leave the passage out. The passage stays marked in the manuscript while you write.

#### Choose what a request may read

By default the assistant may consult the whole book. To write or discuss a scene without what comes later, click in the scene, open the **+** menu of the prompt and choose **Sources…**, then **Up to this scene**. A label beside the prompt shows it. No later chapter, no story bible and no earlier answer about the whole book is sent. The choice stays until you click the × of the label or choose **Whole book**. Tasks that read the whole book, such as `/council`, say so and send nothing.

Open **Context sent** under an answer to see which chapters, excerpts and summaries went with the request.

#### Attach notes to a request

To talk about one note, open it in the **Notebook** and click the bubble above it. The model gets that note and your message, and nothing of the book. With **Propose a text**, it writes the note again, or the words you selected in it, and you accept or refuse what you read. The exchange is not kept once you leave the note.

To use notes in a request about the book, attach them. The assistant never reads the notebook by itself. Open a note and choose **Attach to the assistant**, or choose **Attach a note…** in the **+** menu of the prompt. Nothing is sent yet. **Context of the request** shows the exact text of each note and where it will go. **Take off** removes one, and the × of the **notes** label removes all. The notes themselves stay in the notebook.

Write your message and send it as usual. A question, a rewrite, a new scene, an opinion and a review can use up to 12 notes. The other tasks, such as `/council`, `/compare` or `/check`, say that they do not use notes and send nothing. The notes leave with this message only: attach them again for the next one. After an error or a stop, they stay with your message. If a note changed in the meantime, Plume shows its new text and waits for you to send again.

With **Up to this scene**, a note about a later part of the book is refused, and so is a note whose place is not certain. Free notes and notes about the book are allowed: you know what is in them.

The conversation keeps the answers, and an answer can repeat what a note says. Choose **New conversation** under **What leaves, what stays** to go on without that history.

Set the **AI** of a note to **Private** to keep it from ever being attached. **Reveal to keep for later** tells the model not to disclose the note. It can still let it slip, so read its text again.

A review in the chat opens with its grade and a short judgment. Open **Detailed assessment** for the grade of each category, and a recommendation to read it, correct its passage or go there. The arrow at the top of the assistant then brings you back to where you were. After you change a chapter, evaluate it again to get new links.

Open **Tools → Revision Sessions** for saved alternatives, constraints and drafts you provide yourself. Enter optional references one per line, such as `@style` or `@decision:<uuid>`. [Reference rules and session behavior](design-notes.md#saved-selection-and-continuation-sessions)

Open **Usage** from the assistance settings or from the header of the assistant to see the requests and tokens that Plume used on this computer. Open saved reviews from the chapter's dropdown to see their connection, billing mode, findings, proposed changes and recorded usage. A paused subscription workflow offers **Preview metered recovery**, which preserves the checkpoint and prepares a fresh request for separate approval. Accepting a patch writes a new exact revision. [Desktop persistence and authoring rules](design-notes.md#desktop-authoring)

## Story Bible

**Story Bible** opens on an overview of the book: the main characters, who is in the chapter you are writing, then the places, objects and groups. The main characters are those who act in the most chapters or, where no event is recorded, those the text names there. Select a name to open its page, or the title of a list to see all of it. The side list has the same groups, and an arrow folds each one. Search by name or by another name, with or without accents. The arrows at the top, or **Alt+Left** and **Alt+Right**, go back and forward, and each page comes back where you left it. The whole workspace works with the AI off.

Use **+** or **Edit page** to write Markdown and `[[Page name]]` links. Saving publishes your text at once, and **Source and revision history** keeps every earlier version. Decisions that name a page appear on it. **To check** gathers what waits for an answer, and nothing else depends on it.

### Follow a page through the chapters

The marks on a card or a page stand for the chapters. The darker a mark, the more often its chapter names the page. Plume counts the words of the text itself: a character who is named may well be away. In a long book a mark stands for a few neighbouring chapters of one volume.

Select a mark, or move along them with the arrow keys and press **Enter**, to read each passage and the events of the chapter. They say who takes part, and what is only planned or remembered. Select a passage to go to it in the manuscript. **Back to where I was writing** then returns to your chapter, cursor and selection.

Under **In this chapter**, those who take part in an event are apart from those who are only named.

### Arrange the overview

Right-click a page, or open its **⋯** menu, to put it first in the overview, move it, add it to your favorites, or stop suggesting it. **Back to the suggestions**, with a right-click on the title of the first list, undoes your choices. **Show under…** puts a page in a category of your own. This changes only where it is listed: its text, its links and the analysis stay the same. Deleting a category asks where its pages go.

### Your notes beside a page

A small mark says that you have written notes about a page. Select it, or **Notes** at the top, to read them beside the page. **Add a note** there, or on an event, writes one in your [notebook](#notebook), linked to the page. A linked note stays an idea: nothing of it enters the story, and a link lets no model read it.

### Read only up to a point

**Whole story**, at the top, limits the Story Bible to what the text has said by the start or the end of a chapter or scene. Later names, events, counts and chapter titles are left out. So are your notes, the written articles and **To check**, which know the whole book. The choice stays until you change it. If the chapter or scene is deleted, nothing shows until you choose again.

At the end of a scene or chapter, **Keep the assistant to this point** limits your next requests in the same way. Nothing is sent before you write one.

**Compare two moments…**, in the **⋯** menu of a page, sets what is recorded at two points of the book side by side, each line with its passage. On a character, **What … knows** lists only what a passage proves. Being named in a chapter does not mean knowing what happens there.

### Export the pages

Choose **Export wiki** to save approved pages, links, categories, and an index as a local [MediaWiki XML import file](https://www.mediawiki.org/wiki/Help:Import). Pending drafts and decision histories stay in Plume.

### Analyze the book

Choose **Tools → Analyze the book**, or **Analyze the book** in the Story Bible. The model connected for questions reads each scene once and fills the Story Bible with its characters, places, groups, objects and events, with their order and what they change. You can keep writing while it runs, and stopping keeps the scenes already read. Later runs read only new and changed scenes. The text of those scenes goes to the connected provider, and a metered connection asks for approval first. The analysis runs in the background: the status bar shows its progress, a button to see it and one to stop it. Plume never starts the model by itself.

When you change the manuscript, the status at the top of the Story Bible counts the scenes to update. From that moment the assistant no longer uses what rested on the rewritten words. Choose **Update** when you want the Story Bible to follow: the model reads only what changed. [Analysis rules](design-notes.md#story-analysis-in-the-desktop)

When the run ends, Plume adds what leaves no doubt to the Story Bible, marked **found by AI**, and uses it from then on. You have nothing to confirm: remove what is wrong, and Plume does not add it again. **Confirm** on the timeline protects an event from later readings. **⋯ → Analysis in detail** shows what was found scene by scene, with every name and passage. There, **Undo** removes an event, and **Remove them all** takes back everything you have not confirmed. Pages stay.

What Plume cannot settle appears in **To check**, in the side list of the Story Bible. Similar names such as "Mr. Fogg" and "Phileas Fogg" are compared by the model and joined when they mean one person. Another name joined to a page is listed on it as an alias, with **Separate** beside it. When the model cannot tell or several people fit, **Who is who?** asks you, and the events that use the name follow your answer. Two changes that contradict each other wait until you remove the wrong one with **×**. For the other events, select **Accept** or **Refuse**. Plume creates the missing pages, records the event in its place in the story, and records what it changes, each with its passage. In **Analysis in detail**, you can also choose when a scene happens. Select a name with a dashed border to create its page, make it another name of an existing one, or ignore it. If you rewrite the passage of an accepted event, Plume asks you to confirm it. [Acceptance rules](design-notes.md#answers-to-the-story-analysis)

### See where each character stands

A page of the Story Bible shows, below your own text, where its story ends and every event it takes part in, chapter by chapter. For a character, that is the last known place, what they hold, their condition, role and relationships, and what they know or believe. A place shows who is there, and an object who holds it. Select a line to go to its passage.

While you write, choose **View → People in the scene**. The panel follows the scene you are in and shows its people as they are when it opens, what the scene changes for them, and their last appearance. It also works for a new scene that the analysis has not read yet, from the names you wrote. A condition shows the chapter it comes from, because nothing in the text may say when it ends. [Sheet rules](design-notes.md#character-sheets)

To remove a mistake, choose **Edit page**, point at the line and select **×**. The value from before shows again, and the analysis does not put the mistake back. **Cancel** restores the line.

### Write the text of a page

**Write this page** asks the model for an article about the page, from the scenes that name it. The model takes notes, checks them against the scenes, writes the text and compares it with the book. Each passage has a number: point at it to read the words of the book, or select it to go there. The work runs in the background, and what was read is kept if it stops.

**Write these pages…**, in the status at the top, writes the main pages in one go, the most present first. Choose how many, and Plume shows the number of requests and an estimate of the time first. With a local model, a long list can take several hours.

After a change in the book, a text that may be outdated says so. **Update the text** on the page, or **Update the texts** in the status at the top, writes it again when you decide. With **Edit page** you can change the title and the words of each part. What you change stays yours, and **Let Plume write it** gives the part back. [Writing rules](design-notes.md#story-analysis-in-the-desktop)

### Add images to a page

Choose **Edit page**, then **+ Add an image**, or paste a copied image. PNG, JPEG, GIF and WebP files of up to 4 MB are kept in the project. Write a caption, and choose **Put first** for the main image.

**Describe an image to create…** prepares a description from what the book says about the page: looks, age, occupation. Correct it, choose a style for the book, then **Copy the description** and paste it in the image tool of your choice. Plume does not create the image and sends nothing.

### Work with proposals and decisions

Open a project, then choose **Story Bible** in the top bar. The side list searches approved pages by name and alias. **⋯ → Candidates** shows proposed Markdown and its revision history, with actions to defer, reject, or approve the current candidate. Choose **⋯ → Import Markdown** to start from a file. Pages proposed by an import, the CLI or an MCP client wait there for your approval, and appear in **To check**.

**⋯ → Decisions** lists active approvals and open candidates. Choose **⋯ → Propose a decision (JSON)** to start from a definition. Reopen an approved decision to create a candidate, revise it from JSON, and choose **Preview direct references** to see pinned references before approval. The history picker opens exact older revisions for inspection. [Decision and reference format](design-notes.md#decision-registry-and-explicit-impact-preview)

### Inspect facts and link passages

Open **⋯ → Fact inspector** in the Story Bible. Search by subject or property, then open a fact to see its evidence, known uses, and candidates. **Go to passage** opens the exact source in the manuscript. To work in the other direction, select text within one manuscript block and right-click **Inspect fact references**.

With a passage attached, choose a fact, a literary relation, and a reason, then select **Stage link**. Review the pending link before approving it. Links are private by default. Choose **Reader-visible from this scene** to set a disclosure boundary for the link.

## Timeline and character state

Open **Timeline** in the Story Bible to see the recorded events from left to right, with one row for each character. For a long book, an overview has one column for each chapter and one row for each main character, darker where more happens. Select a chapter to go to its events. **Order of the story** and **Order of the book** switch between when things happen and when they are told. A chapter number in italics marks something told at another point of the book. Memories and dates found in the text are written on the event, and plans stand under the event told before them. A dotted line between two events means that nothing says which one comes first. Select an event to see who takes part, what it changes and its passage. Drag it to move it, or use **Earlier** and **Later**. Plume shows the new place first, and refuses one that contradicts recorded dates. Events without a place wait below the line. Select a character's name to see only their events. [Order rules](design-notes.md#visual-timeline)

To add an event yourself, select a passage in the manuscript, right-click it and choose **Create an event**.

Use **Character state** to choose a character, a scene, and a point in that scene. Right-click **Character state** in the manuscript to open the inspector at the current scene. You can jump to current evidence and include historical observations. A scene boundary without a story-time anchor keeps time-specific values unresolved.

A fact can say that an event brought a value about, with `"story_scope": {"kind": "since", "event_id": "<event-id>"}`. The value then holds until another recorded change. When the order of two changes is unknown, the state lists the possible values. Beliefs are listed apart from facts. **Version** previews pending facts or an alternative without approving them. [State rules](design-notes.md#state-from-changes-and-observations)

The timeline also checks that the recorded dates, order and delays can all hold. A contradiction lists the statements behind it with their passages. One that needs an estimate is shown as possible. Events without an exact date show when they can start. [How the check works](design-notes.md#chronology-check)

## Change something across the book

Choose **Tools → Review story changes**, or **⋯ → Review story changes** in the Story Bible, to open **Change Impact**. A pending successor also has a **Review change impact** button. Select one or more eligible candidates for a rename, attribute change or rule change, choose the manuscript scan scope, and click **Preview change impact**. The report shows the original and proposed values, dependency paths, exact name mentions and gaps in coverage. Filter findings by change or chapter, or show only ambiguous mentions.

Pending canon successors created with `canon propose` also appear in **Change Impact** for event timing and revelation edits. The **Continuity** section compares registered event order and foreshadowing, with separate manuscript-order and story-time results for individual audiences.

Use **Saved previews** to reopen a recent report or enter its full SHA-256. **Recheck preview** verifies the frozen inputs and marks the report stale if they changed. Desktop and CLI previews share the same report files. [CLI usage](cli.md#preview-change-impact)

For a deeper review, open **Semantic scan** in a current report. Choose a chapter, a scene range, an input budget and a trusted local model. The default origin `http://127.0.0.1:11434` matches a local Ollama installation. Enter the ID of an installed local model. **Prepare scan plan** shows the scope, skipped scenes and exact request checksums. **Approve and run scan** sends the approved requests to that server. **Cancel scan** stops Plume's active request and leaves completed findings available. A model server can continue computing after the connection closes.

Under **Staged repairs**, load a repair plan JSON for the open preview and choose **Stage and validate**. Review the combined chapter diffs, prerequisite order and any remaining issues. **Recheck stage** verifies its inputs. **Cancel stage** closes the exact stage and keeps its review history. [Repair plan format](cli.md#stage-grouped-repairs)

A current validated stage offers **Commit staged repairs**. Enter the author name and confirm **Commit with open issues** to publish the affected chapters together. Select **Activate reviewed worldbuilding changes** to include the stage’s reviewed entity, canon-record, and book or universe decision successors. Plume carries forward evidence from unchanged, identified blocks and rebinds exact references among the selected successors. The same stage shows the commit receipt and offers **Revert repairs** while the exact committed revisions are still current.

## Translate

Open **Translation** and select a chapter. Open **Target language** to search by language or regional variant. Set a preferred language to pin it above your most-used targets. Choose **Open pair** when ready. Leave **Edition** blank for the default track. Choose a recorded **Alignment** to navigate both panes by the same group. The source pane shows the frozen source, and the workflow pane shows current audit findings, intake blockers and approval status. Highlighted glossary terms open the matching entries. **Find related examples** looks up approved calibration examples for the selected group.

Edit the target pane and choose **Save target revision**. On a recorded alignment, the save checks the selected group and preserves the surrounding target bytes. Saving changed text opens the new draft, which needs a fresh alignment and review. Use the alignment menu to read previous pairs. The CLI records alignments and runs the audit and publication workflow. [Translation draft and review commands](cli.md#configure-a-translation-track-and-approve-its-source)

## Report a problem

Open **Help → Report a problem…**, describe what happened and save the report. It never contains the text of the book, and Plume sends it to nobody. Attach it to an [issue](https://github.com/fveilly/plume/issues) yourself, after reading what it says.
