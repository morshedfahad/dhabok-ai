import type messages from "./messages/en.json";
import type { Locale } from "./src/i18n/config";

// Type-safe translations: using a key that doesn't exist in en.json fails the
// type check, and check-messages.mjs makes sure bn-BD has the same keys.
declare module "next-intl" {
  interface AppConfig {
    Locale: Locale;
    Messages: typeof messages;
  }
}
