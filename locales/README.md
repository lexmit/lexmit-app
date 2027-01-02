# Translating lexmit-app

The interface strings live here, one JSON file per language. `en.json` is the source. A language
appears in the app's interface menu once it has at least one translation.

## Translate with the app

lexmit-app is a translation editor, so the easiest way to translate it is with itself.

1. Build and start the app as described in the [README](../README.md#run-the-prototype).
2. Choose **Add project...** › **From a folder on this computer...** and select your clone of
   this repository. When the app asks how to use the folder, choose **Use my folder directly**.
3. Choose your language. **All** lists every key with its English. **Missing** rows need a
   translation, and **Review** rows are translations whose English changed since they were
   accepted.
4. Type a translation and press **Ctrl+Enter** (**Command+Return** on macOS) to save it and move on. Keep every placeholder
   such as `{count}` or `{name}`. You can move it to wherever it belongs in your language.
5. Click **Record translations** now and then. The first time, enter the name and email you
   want to be credited with, ideally an email linked to your GitHub account.
6. Push your branch and open a pull request titled `i18n: update <language> translation`.
   The app does not open pull requests yet.

To see your translation in the interface, rebuild and restart the app.

## Add a language

1. Create `locales/<tag>.json` containing `{}`. Name it by the canonical
   [BCP 47 language tag](https://en.wikipedia.org/wiki/IETF_language_tag), for example `de.json`
   for German or `pt-BR.json` for Brazilian Portuguese.
2. Open the repository in the app as above and choose the new language. Every key starts as
   Missing.
3. Translate as much as you like. A key you leave out is shown in English.
4. Open a pull request titled `i18n: add <language> translation`.

No code changes are needed. The build finds every JSON file in `locales/`.

## Without the app

The [Lexmit](https://github.com/lexmit/lexmit) command line works too. Run these from the
repository root after `bun install`:

| Command                                     | What it does                                   |
| ------------------------------------------- | ---------------------------------------------- |
| `bun x lexmit status`                       | Coverage for every language                    |
| `bun x lexmit missing <tag>`                | The keys a language is missing, with English   |
| `bun x lexmit translate <tag>`              | Translate a language interactively             |
| `bun x lexmit review <tag>`                 | Keep or edit translations whose English changed |
| `bun x lexmit check`                        | Validate every language                        |

## Translation markers

Lexmit can mark a string with a prefix:

| Value           | Meaning                                                                    | What the app shows |
| --------------- | -------------------------------------------------------------------------- | ------------------ |
| `"Открыть"`     | Translated                                                                 | The translation    |
| `"? Открыть"`   | Translated, but the English changed since. Check it still fits             | The translation    |
| `"! Open"`      | Not translated yet, English copied as a placeholder                        | English            |

A translation whose placeholders differ from the English is shown in English, so a broken
placeholder never reaches the interface.

## After a translation is merged

When locale changes reach `main`, the
[translation bot](../.github/workflows/translation-status.yml) updates the review markers,
translator credits and the status table in the README. It also runs weekly.
