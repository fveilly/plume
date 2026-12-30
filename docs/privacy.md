# Privacy

Today, Plume has no server, no account and no telemetry. Your books are folders of files on your computer. This page describes the current version.

## What leaves your computer

| When | What is sent | To whom |
|---|---|---|
| AI is off, or the local simulation is chosen | Nothing | Nobody |
| A local server is chosen | The request and the passages it needs | The model server at the address you set. Plume accepts only addresses of this computer |
| The ChatGPT plan is chosen | The request and the passages it needs, with `store: false` | OpenAI, under the terms of your ChatGPT account |
| OpenAI Responses is chosen | The request and the passages it needs, after your approval | OpenAI, under the terms of your API account |
| You start an MCP server from the command line | The passages you allowed | The program you connect, which may send them on |

For questions, rewrites and checks, "the passages it needs" can be whole chapters, or the whole book when it fits in the model's window. Analyzing the book sends every scene of the book, once.

The installer downloads Microsoft's WebView2 if Windows does not have it. Remote images in a manuscript are not loaded.

## What stays

- Conversations, reviews, earlier versions and records of use are kept inside the project folder, under `.narrative`. If you share the folder, you share them.
- Sign-ins and API keys are kept in the data folder of the app, never in a project. On Windows they are encrypted for your Windows account. Elsewhere only your user can read the files.
- `OPENAI_API_KEY` is read from the environment and never saved.
- The report of **Help → Report a problem…** never contains the text of the book, and Plume does not send it.

To sign out of ChatGPT, open **File → Settings → Assistance**. Plume then asks OpenAI to cancel the sign-in and removes it from the computer.
