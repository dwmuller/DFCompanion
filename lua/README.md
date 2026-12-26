# DF Companion

DF Companion (DFC) is a FUN! *experiment* in providing an AI a view into your
Dwarf Fortress game so that it can intelligently discuss it with you.

Have you ever had a long discussion with one of the online search AIs about your
game, looking for advice on how to manager your fortress? Did you ever wish that
the AI could *see* your fortress and its denizens, so you wouldn't have to keep
describing them to it? Then you might find this mod to be of interest.

Prequisites:

- Dwarf Fortress
    - DFC has only been tested with the Steam version.
- DFHack
    - DFC depends heavily on its framework.
- Access to a running AI model via a standard application programming interface (API).
    - This is the hard part, described below in more detail.

What DF Companion provides:

- A running process that provides a user interface to your browser and acts as
  intermediary between the AI and the game.
- An in-game plugin command, `dfcompanion`, that you can use to start and stop
  the process and launch the Web UI in your default browser.
- A large set of DFHack Lua scripts for data retrieval in formats helpful to the
  AI. These are used by the separately-running process.

The user interface runs entirely in your browser and provides:
- A chat interface to talk with your AI.
- A flexible configuration system for
    - Defining/selecting an AI provider.
    - Selecting AI models and defining profiles for them.
    - Defining "Personas" that let you customize the personality of your AI
      companion.
- Normally, the AI only runs when you send it a prompt.
- Automatic AI interaction options (off by default):
    - Inform the AI of urgent announcements as they occur in the game. 
    - Prompt the AI to examine the game once per game day.
- Optionally, a means of monitoring what the AI interactions are costing you.
- Optionally, a configurable spending limit which, when exceeded, can cause AI
  interactions and the game itself to be paused. This can prevent runaway costs
  if you leave the game running unattended and have any of the automatic AI
  interaction options turned on.


## Installation

TODO: Unzip/xcopy install, eventually also from Steam Workshop.

You should install with Dwarf Fortress stopped.

## Initial configuration

You *must* configure an AI provider and an AI model profile before you can use
this mod. Otherwise it can't do anything.

Most of us will be using a for-pay online AI provider, so your first step is to
create an account at one of the providers and deposit some money in the account.
DF Companion's running costs are modest but are greatly affected by the provider
and model you use. Smarter frontier models cost much more to run. Some models
may be free to use. You'll have to check the documentation from your provider on
available models and pricing.

If you expect to experiment with different models, OpenRouter can be a good
choice. They offer access to a wide variety of models. For models that run on
another company's infrastructure, there's a small surcharge for the convenience
of using a single provider account.

Once you've chosen a provider and set up an account, start DF Companion from the DFHack console in Dwarf Fortress by running this command:
```
dfcompanion open
```

This will start the DFC background process, and open a browser window or tab. In
the user interface, you'll see a menu at the top. Choose Settings, then
"Providers...". Create a new provider. DFC has presets for some providers which
will fill in many of the fields for you. Save your changes and close this dialog.

Most providers require the use of a secret API key, which the provider
generates, and which you need to give to DFC. Choose Settings, then "API
keys...". Add your provider's API key and then close this dialog.

Next, you have to set up a model profile. Choose Settings, then "Models...".
Create a new model profile and choose the provider you just created. Then fill
in the rest of the data.

We strongly recommend that you fill in the pricing data. Exact billing methods
vary by provider, but DFC supports the most common pricing method, based on cost
per type million tokens, for tokens in three categories. "Tokens" are units of
meaning in text; in English, one word averages about 1.3 tokens. The categories are:

- Input tokens: The tokens sent to the AI. Some come from the text you send in a
  prompt. Some come from the "system text" that you don't normally see, which
  provides context and standing instructions for the AI.
- Cached input tokens: Some text, especially the system text mentioned above, is
  sent to the AI repeatedly. Most AI providers will "cache" some of the tokens
  generated from that text, meaning the text will be processed more efficiently.
  Cached input tokens are often much cheaper than non-cached input tokens.
- Output tokens: Tokens that are output by the AI model. Some of these feed back
  into the model while the model is "thinking" about your prompt. Some of them
  get translated to the text that you eventually see from the AI. Output tokens
  are usually much more expensive than input tokens.

**TODO:** Simplify this initial setup and move some of the detailed how-AI-works discussion elsewhere.

**TODO:** Provide more suggestions for starter configuration.

**TODO:** Provide screenshots.


**NOTE:** It's possible to run an AI locally if you have the hardware to
support it. Running a local AI is a whole topic in itself that we can't cover
here. Some frameworks that can help with that are  Ollama and Magnitude. Not yet
tested with DFC.


