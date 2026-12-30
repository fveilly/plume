# Changelog

## Unreleased

- Long books always save: the history of a book no longer reaches a size limit after many saves. The first save converts the project, and Plume 0.2.0 can no longer open it
- Earlier versions of a chapter: compare them with the text now, and bring one back
- A version from an opinion shows what it changes in the manuscript before you accept it, and a long proposal opens in full before it can be accepted
- A rewritten passage keeps the line endings of the file
- The menu opens from an icon at the top left, or with F10, and leaves its line to the text. **Settings → General** can bring the menu bar back. The menus that open are dark with a dark theme
- More room for the text: a lower header with the settings at hand, tools with icons, and no more frames around the page and the assistant
- A column of chapters for long books: each chapter shows its place, and the book its chapters and words. One + adds a chapter, a scene or files. Drag the edge of the column to size it, or hide it with the button beside the logo
- Quieter tools around the page, and a selection in a color of its own. Text is easier to read in every theme and with your own accent color
- Choose how wide the text runs, from compact to the full page, with the button beside Focus or in the settings. The page beside its preview has a width of its own. Lines are wider than before at first and a little closer to each other, and the width follows the size of the text
- What is marked in the text differs by shape and not only by color: a frame around a search match, a full line under the passage kept for the assistant, dots under a spelling, dashes under a remark
- Marks and line numbers stay on their words in every width and text size, also at the end of a long chapter. Line numbers are small, grow a little with the text and stand on its lines
- Reviews that are easier to scan in the chat: what was read, the grade, a short judgment, then the details and each recommendation to open
- The chat stays where you read when an answer arrives. If you were at the end, a long answer shows from its first line
- A link of the assistant into the text has a way back, and one that no longer works says why
- The assistant holds its own prompt, and the page keeps its full height whatever you write there. The assistant no longer grows with a wide screen: drag its edge for another width, double-click for the automatic one. In windows under 1,500 pixels, the chapters make room for it
- An empty conversation offers where to begin: review the chapter, check the consistency or discuss the manuscript. Nothing is sent before you say so
- A dot on **Assisted** tells that an answer came while the assistant was out of sight
- The button of the prompt takes the selected passage, as Ctrl+Space does
- The same request can be sent again after you refuse or undo its change, and is about the passage selected now
- The prompt opens in Focus too, from its button or with Ctrl+Space, and no longer ends Focus. In Write and Split it stands under the text and its line numbers instead of across the page, keeps the selected passage in sight, and Escape goes back to the text
- A short message shares one line with its buttons. A longer one takes the full width above them, under the selection or the review it is about, and the end of the conversation stays in sight
- The prompt of the assistant shows when your message is about the text selected in the manuscript. The × leaves the selection out, and Tab moves out of the prompt
- A question about a recommendation goes to its review, also while a proposed change waits for your answer
- A lower status bar that names the AI provider beside its model, and no longer says "saved" while the file has changed on the disk
- With the high contrast of Windows, the marks for spelling, search and the kept passage stand under their words
- Looking for a new version no longer blames the internet connection when GitHub has none to offer
- Messages at the bottom of the window always leave by themselves, also after a click in the menu bar, and no longer cover the prompt of the assistant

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
