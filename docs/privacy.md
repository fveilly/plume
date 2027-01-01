# Privacy

Today, Plume has no server, no account and no telemetry. Your books are folders of files on your computer. This page describes the current version.

## What leaves your computer

| When | What is sent | To whom |
|---|---|---|
| You write with AI off, or with the local simulation | Nothing | Nobody |
| A local server is chosen | The request and the passages it needs | The model server at the address you set. Plume accepts only addresses of this computer |
| The ChatGPT plan is chosen | The request and the passages it needs, with `store: false` | OpenAI, under the terms of your ChatGPT account |
| OpenAI Responses is chosen | The request and the passages it needs, after your approval | OpenAI, under the terms of your API account |
| You let Plume look for new versions, or choose **Help → Check for updates…** | A request for the list of the latest version. GitHub sees your IP address, as any website does, and nothing about your books | GitHub |
| You click **Update** | A request for the installer or the package. On Linux, the system may also get missing parts from its own package sources | GitHub |
| You start an MCP server from the command line | The passages you allowed | The program you connect, which may send them on |

For questions, rewrites and checks, "the passages it needs" can be whole chapters, or the whole book when it fits in the model's window. Analyzing the book sends every scene of the book, once.

The notes of the notebook leave only when you attach them to a request, or when you ask the assistant about one note in the notebook, and for that request alone. The kind of the note, its title, its text and whether it is a reveal are sent. Its place in the book, the passage kept with it and your other notes are not. The preview of the request shows the text and the destination. A note set to **Private** is refused before any request is built. An answer can repeat a note, and later messages of the same conversation may send that answer again.

In the **+** menu of the prompt, **Sources…** can keep a request to what comes before the end of the open scene. Nothing after it is sent then, by the request or by a search of the model. **Context sent**, under an answer, lists what left with it.

Plume has no search on the Web, and a model cannot make it open a page.

Plume asks once whether it may look for new versions when it starts. Until you say yes, it does not. You can change your answer in **File → Settings → General**.

The installer downloads Microsoft's WebView2 if Windows does not have it. Remote images in a manuscript are not loaded.

## What stays

- Conversations, reviews, earlier versions and records of use are kept inside the project folder, under `.narrative`. If you share the folder, you share them.
- The notes of the notebook are kept there too, in `.narrative/notebook`, as files that are not encrypted. So are their folders and links, their earlier texts, the bin and the texts that could not be saved, in the folders beside it whose names start with `notebook-`. Deleting a note for good removes its earlier texts too. **Private** keeps a note from the models, not from a person who has the folder. Plume tells Git to leave those folders out, so a copy made with Git has no notes. A copy of the whole folder has them.
- Documents added to the references of the notebook, or with `plume library`, are copied to `.narrative/library`, not encrypted, and Git leaves them out too. Removing one deletes its copies.
- The pages you put first in the Story Bible, your favorites and your categories are in `.narrative/bible-view.json`, which Git leaves out. The pages opened last and the point up to which you read stay in the settings of Plume on this computer. None of them is sent to a model.
- Sign-ins and API keys are kept in the data folder of the app, never in a project. On Windows they are encrypted for your Windows account. Elsewhere only your user can read the files.
- `OPENAI_API_KEY` is read from the environment and never saved.
- The report of **Help → Report a problem…** never contains the text of the book, and Plume does not send it.

To sign out of ChatGPT, open **File → Settings → Assistance**. Plume then asks OpenAI to cancel the sign-in and removes it from the computer.
