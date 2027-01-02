# DFCompanion: an AI companion for Dwarf Fortress

Have you ever described your fortress to an AI, hoping for advice, and wished it
could just *look* at the state of your game itself? DFCompanion lets it do that.
It runs alongside the game, reads your fortress through
[DFHack](https://docs.dfhack.org/), and gives you a chat window where you can
ask what's going on, why, and what you might do about it.

You stay in charge: the only thing the companion can do to your game is pause it.

![screenshot of DFCompanion's chat interface](docs/images/dfc_chat.png)

> DFCompanion is an early-stage experiment. Expect rough edges, and expect the AI
> to be wrong sometimes.

## What you need

- Windows (64-bit)
- Microsoft's WebView2 Runtime, which most Windows 10 and 11 computers already have
- Dwarf Fortress 53.18 with DFHack 53.18-r1
- An API key from an AI provider. This is usually a paid service, billed
  separately from any chat subscription you may have. The
  [user guide](docs/user-guide.md#choosing-an-ai-provider) explains how to get one.

## Quick start

1. [Download DFCompanion](https://github.com/dwmuller/DFCompanion/releases/latest), then run `dfcompanion.exe`.
   Windows will probably [warn about an unrecognized
   app](docs/user-guide.md#install).
2. Start Dwarf Fortress with DFHack. Accept DFCompanion's offer to install its
   scripts, and restart the game when asked.
3. Under **Settings → Model profiles**, add a model profile, with its provider
   and API key. Then select it with the **Model:** button below the chat box.
4. Load your fortress and ask a question.

The [user guide](docs/user-guide.md) walks through each step.

## Cost and privacy

Your questions, notes and information about your fortress are sent to the AI
provider you choose. Check its prices and data-use terms first. DFCompanion can
estimate what you're spending and stop at a limit you set. API keys are kept in
the Windows credential store.

## More information

- [User guide](docs/user-guide.md): setup, everyday use and troubleshooting
- [Report a problem](https://github.com/dwmuller/dfcompanion/issues)

For developers:

- [Building from source](BUILDING.md)
- [Architecture and design notes](notes/README.md)
- [Telemetry](docs/telemetry.md)
- [Writing game knowledge articles](docs/knowledge-articles.md)

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
