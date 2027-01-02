# DFCompanion user guide

- [Before you start](#before-you-start)
- [Install](#install)
- [Choosing an AI provider](#choosing-an-ai-provider)
- [Set up your AI](#set-up-your-ai)
- [Using the companion](#using-the-companion)
- [Keeping costs under control](#keeping-costs-under-control)
- [Privacy](#privacy)
- [Troubleshooting](#troubleshooting)
- [Uninstall](#uninstall)

## Before you start

You need 64-bit Windows, Dwarf Fortress 53.18 and DFHack 53.18-r1. DFCompanion
has only been tested with the Steam version of the game.

DFCompanion does not include an AI. It connects to one that you choose, using
your own account.

## Install

1. [Download `dfcompanion.exe`](https://github.com/dwmuller/DFCompanion/releases/latest)
   and put it in any folder you like. There is no installer.
2. Run it. Windows will probably warn about an unrecognized app, because
   DFCompanion is new and not signed. If you downloaded it from the link above,
   choose **More info**, then **Run anyway**.

   The DFCompanion window opens, along with a console window. Closing the
   DFCompanion window quits the program.
3. Start Dwarf Fortress with DFHack. You can also do this first; the order
   doesn't matter.
4. DFCompanion offers to install its scripts into your game's `mods` folder.
   Accept, then restart Dwarf Fortress when it asks.

After you update DFCompanion, it will offer to update the scripts in the same
way. You can check them at any time with **Tools → Check mod health…**.

## Choosing an AI provider

If AI services are new to you, here are the terms you'll meet:

- A **provider** is a company that runs AI models and charges you to use them.
- A **model** is a particular AI. Providers offer several. More capable models
  usually cost more.
- An **API key** is a secret password that lets a program use your account.
- **Tokens** are the units providers bill for: pieces of words. An English word
  is a bit more than one token on average.

Paying for a chat app (such as ChatGPT or Claude) does **not** include API use.
You need an API account, which is billed separately.

Some places to start:

| Provider | Why pick it |
| --- | --- |
| [OpenRouter](https://openrouter.ai/) | One account and key for models from many companies. Good for trying things out. |
| [Anthropic](https://console.anthropic.com/) | The Claude models, direct from their maker. |
| [OpenAI](https://platform.openai.com/) | The GPT models, direct from their maker. |
| [DeepSeek](https://platform.deepseek.com/) | DeepSeek's models, direct from their maker. |

DFCompanion has presets for these and several others. Any service that offers an
OpenAI- or Anthropic-style API should also work. Free models and models running
on your own computer (for example with Ollama) are possible too, but this guide
doesn't cover them.

> **Read your provider's terms before you sign up.** They may limit who can use
> the service (for example by age or country), what it may be used for, and what
> happens to the data you send. They differ between providers and change over
> time. It's up to you to make sure your use is allowed.

> **Why isn't Google Gemini listed?** DFCompanion deliberately has no preset for
> it. At the end of 2026, Google's
> [Gemini API terms](https://ai.google.dev/gemini-api/terms) limit it to
> professional or business use, and forbid it in applications likely to be used
> by people under 18. A companion for a game fits neither condition well.

Sign up with the provider, add credit if it requires that, set a spending limit
there if it offers one, and create an API key.

## Set up your AI

Choose **Settings…** in the menu bar and open the **Model profiles** page. You
can do everything from there:

1. Choose **+ Add model profile** and give it a name.
2. Choose **New provider…**, pick yours under **Start from a preset**, and choose
   **Save provider**. The preset fills in the connection details.
3. Choose **Add key**, paste the API key you created, and choose **Save key**.
   Never paste a key into the chat.
4. Under **Model ID**, open the drop-down to see the models your provider offers,
   or type the exact ID.
5. Under **Estimated cost pricing**, copy the three prices per million tokens
   (input, cached input and output) from your provider's price list.
6. Choose **Apply**. The other settings have reasonable defaults.
7. Back in the main window, choose the **Model:** button below the chat box and
   select your new profile.

> **Enter all three prices.** The spending safeguard is on by default, and it
> pauses the companion if a price is missing. You can instead turn the safeguard
> off on the **Spending** page, but then nothing limits your spending.

To try another model from the same provider, add another profile and choose that
provider from the list. Its key is already saved. You can change providers and
keys later on the **Providers** and **API keys** pages.

## Using the companion

Load a fortress, type a question and press Enter. (Shift+Enter starts a new
line.) The companion takes an initial look around when it starts, which uses a
small amount of your credit.

Things to try:

- "What should I be worried about right now?"
- "Why is nobody hauling stone?"
- "Which of my dwarves are unhappy, and why?"

Your conversation and the companion's notes are saved with your fortress.

### Buttons and menus

- **Pause** (next to the **Chat** heading) stops the companion, including
  automatic comments. Choose **Resume** to continue. It does not pause the game.
- **Persona:** changes the companion's personality for this fortress. Write your
  own on the **Personas** page in Settings.
- **Roll back**, on your earlier messages, rewinds the conversation to before
  that message. It does not rewind the game.
- **View** switches between light and dark themes, or follows your system's.
- The two icons at the top right of the conversation copy it as Markdown and
  filter which messages are shown.
- **Help → Game knowledge** shows the reference articles the companion can read.

### Letting the companion speak up

Normally the AI answers only when asked. On the **This fortress** page in Settings you
can turn on:

- **Respond to urgent announcements**
- **Periodic check-ins**, once per game day

The companion beeps when it has something to say on its own. Both options are off
by default because they spend money while you aren't typing.

### Chat commands

Type `/help` for a list. For example, `/remember <text>` saves a note for the
companion, and `/notes` lists the saved notes.

## Keeping costs under control

The **Est. cost** figure at the bottom of the window is DFCompanion's running
total, across all fortresses and models. Choose it to open the Spending page in Settings. It is an estimate based on the prices you
entered. Your provider's bill is what counts.

On the **Spending** page you can set the spending limit, and choose to pause the game when the limit is reached. The limit
is checked between answers, so the last one can take you a little over. Set a
limit with your provider as well.

To spend less, use a cheaper model and leave the automatic options off.

## Privacy

- Your messages, notes and information about your fortress go to your AI
  provider. Read its data-use terms.
- The companion can consult the Dwarf Fortress Wiki and the DFHack
  documentation. Those sites can see which pages it reads and your IP address.
- API keys are stored in the Windows credential store, not in DFCompanion's files
  or your saved game.
- DFCompanion accepts connections only from your own computer.
- It records usage statistics on your computer only, without your messages or
  game data. Start it with `--no-telemetry` to turn this off.

Links in the AI's answers may be wrong or unsafe. Check where one goes before
opening it.

## Troubleshooting

**The window doesn't appear.** DFCompanion needs Microsoft's WebView2 Runtime,
which most Windows 10 and 11 computers already have. If it is missing, a message
gives you the download link.

**It doesn't connect to the game.** Make sure Dwarf Fortress is running with
DFHack, then look at **Tools → DFHack connection…** and **Tools → Check mod
health…**.

**The companion says AI processing is paused.** Read the message in the
conversation to see why: often a wrong key or model ID, a missing price, or a
reached spending limit. Fix it, then choose **Resume AI processing**.

**Still stuck?** [Report a problem](https://github.com/dwmuller/dfcompanion/issues).
Never include your API key.

## Uninstall

1. Delete your keys on the **API keys** page in Settings, then close DFCompanion.
2. To remove saved chat data, load your fortress, type `dfcompanion clear-all` in
   the DFHack console, confirm, and save the game.
3. Delete `dfcompanion.exe` and the `mods\dfcompanion` folder in your Dwarf
   Fortress folder.
