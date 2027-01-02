# Changelog

## 0.5.0

- Keep a copy of the folder of your project before you update, in case you want to go back. The first time Plume 0.5.0 opens a project, it moves what the AI found in your scenes and wrote for the pages into one file, `readings.sqlite`. Plume 0.4.0 still opens the project, but shows the book as not analyzed, without your categories or the pages you put first
- The Story Bible opens on an overview: the main characters, who is in the chapter you are writing, then the places, objects and groups, all in one page that reads well with the AI off
- Marks under each character show the chapters that name them. Select one to read the passages and the events, then go to the text and come back to where you were writing. Someone who is only named is never shown as present
- Back and forward, folded groups, favorites, recent pages, and a search that ignores accents and says when two pages have the same name
- Put the pages you want first, and file them under categories of your own. The pages themselves do not change
- Your notes show beside the page they are about, and you can write one from a page or an event
- Read the Story Bible only up to a chapter or a scene. Nothing of what comes later shows, not even a name or a count. The assistant can be kept to the same point
- Compare what is recorded about a page at two moments of the book, and see what a character knows at the point you read to
- The Story Bible of a long book opens sooner, above all the first time in a day. Plume keeps one file with a copy of its many small ones, and makes it again by itself if it is lost
- The state of the analysis is at the top of the Story Bible, and the other commands are under **⋯**

## 0.4.0

- The notebook has its own tab, **Notebook**, between the manuscript and the Story Bible. Write long notes there in Markdown, with a preview, a search and a focus mode. Notes save themselves
- **Ctrl+Alt+N** now always writes a free idea, even when text is selected. It waits under **To sort**. To write about a passage, use **Annotate**, **Ctrl+Alt+M**
- The window of a quick note is small, opens beside the passage it is about, and no longer darkens the page. It asks for nothing but your text, and grows with it. Click the mark of a note to edit it there
- Folders, tags, favorites, a search in all the notes, and links between notes, pages of the Story Bible and documents
- A deleted note goes to a bin first. Plume also keeps earlier texts of a note, and the text you were writing if it could not be saved
- **Put in the book…** copies a note at the cursor, at the end of a chapter, in a new scene or in a new chapter, after you read the result. **Propose to the Story Bible…** opens a page with its text
- Ask the assistant about one note, or for another way to write it. Only that note is sent, and nothing changes until you accept
- Keep two versions of an idea side by side, and compare them
- The documents that you read for the book have a place in the notebook, under **References**
- The notes beside the text can start with those nearest to the cursor
- With **Up to this scene**, a note about a later part of the book is no longer sent
- Exporting the notebook says how many notes are private, and can leave them out
- Saving a note is much faster when there are hundreds of them
- Plume 0.3.0 still opens these projects. It does not show folders, and cannot save a note longer than 64 KB

## 0.3.0

- An author's notebook, for ideas, doubts and promises to keep. **Ctrl+Alt+N** writes a note from anywhere, with the AI on or off. Notes stay on your computer, apart from the text of the book and from every export of it
- A note can be about a passage: the words you select, or the sentence of the cursor. Point at the small mark beside the text to read it, edit it or delete it. The note follows its passage when you edit the chapter, and stays on a sentence you reword. When Plume is not sure, it shows the possible places and you choose
- Attach notes to one request to the assistant: a question, a rewrite or a review. The prompt shows what leaves and to whom, and the next request starts without them. A note marked private never leaves
- Keep a request to the scene you are in: **+ → Sources…** in the prompt, then **Up to this scene**. The assistant then gets nothing of what comes later in the book
- **Context sent**, under an answer, lists the chapters and excerpts that went with the request
- `plume library`, on the command line, keeps documents about your subject beside the book and finds passages in them
- A damaged search index no longer stops the search: Plume makes it again from the book

## 0.2.2

- The title of a chapter no longer stands twice on the screen: the page starts with the text. The title stays in the file, and Rename changes it
- The scenes of a chapter are short lines to the left of the text, in place of a list in the sidebar. Point at one to see how the scene begins, click it to go there, or drag along the lines to move fast. The eye shows only that scene. Settings → Writing can hide the lines
- A simpler sidebar: the + stands beside the number of chapters and words
- The page of a scene has no more empty lines at its start and end
- The export to Word and EPUB can leave out the titles of the chapters and the marks between the scenes
- The number of words of the chapter, at the bottom of the window, opens its statistics
- Copy a whole chapter: right-click it in the sidebar
- A package for Linux, as an experiment: Ubuntu 24.04, Debian 13, Linux Mint 22 and later. It updates from the app, as on Windows

## 0.2.1

- Before you update: the first save converts a project, and Plume 0.2.0 can no longer open it. Update Plume on each of your computers, and keep a copy of your book
- Long books always save: the history of a book no longer reaches a size limit after many saves
- More room for the text: a lower header, tools with icons, and no more frames around the page. The menu opens from the icon at the top left or with F10, and Settings → General can bring the menu bar back
- A column of chapters for long books, with the place of each chapter and the words of the book. Drag its edge to size it, or hide it
- Choose how wide the text runs, from compact to the full page
- Earlier versions of a chapter: compare them with the text now, and bring one back
- The assistant has its own prompt beside the text. It grows with your message, says when the message is about the selected text, and opens in Focus too
- An empty conversation offers where to begin, and the chat stays where you read when an answer arrives
- Reviews are easier to scan: the grade, a short judgment, then each recommendation to open
- A version from an opinion shows what it changes in the manuscript before you accept it
- Text is easier to read in every theme, and what is marked in it differs by shape and not only by color
- A rewritten passage keeps the line endings of the file
- The same request can be sent again after you refuse or undo its change, and is about the passage selected now
- The status bar names the AI provider and its model, and no longer says that a file is saved while it has changed on the disk
- Messages at the bottom of the window always leave by themselves

## 0.2.0 (first public version)

- Export to EPUB, for e-readers, with the pictures of the chapters
- Updates in the app: Plume can tell you about a new version, and installs it when you click
- Scroll bars show only in the area under the mouse

## 0.1.0 (not published)

- Editor for chapters and scenes in Markdown, with saved versions, preview, statistics and themes
- Local checks of spelling, repetitions and typography
- Import from Word, EPUB, PDF, Markdown and other Plume projects; export to Word
- Several volumes in one project, with one Story Bible
- Story Bible filled from the book by a model, with sources, character sheets, a timeline, images and MediaWiki export
- Assistant for questions, rewrites, new scenes, reviews and checks, through a local server, a ChatGPT plan or the OpenAI API
- Preview of a change across the book, and grouped repairs
- Translation beside the source, with a glossary and checks
- `plume` command with MCP servers limited to what the author allows
- Interface in English, French and Spanish; installer for Windows
