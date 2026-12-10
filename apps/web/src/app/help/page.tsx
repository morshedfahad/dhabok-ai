import { pickText } from "@dhabok/ui/localized";
import { ChevronDown, Mail, MessageCircle } from "lucide-react";
import type { Metadata } from "next";
import { getLocale, getTranslations } from "next-intl/server";

import { buttonVariants } from "@dhabok/ui/button";
import { ContactForm } from "@/components/help/contact-form";
import { apiGet, getSession } from "@/lib/server-api";
import type { HelpSettings } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("help");
  return { title: t("title") };
}

/** Help for Dhabok users: questions and answers, chat, and the contact form. */
export default async function HelpPage({
  searchParams,
}: {
  searchParams: Promise<{ topic?: string }>;
}) {
  const { topic } = await searchParams;
  const t = await getTranslations("help");
  const locale = await getLocale();
  const [res, session] = await Promise.all([apiGet<HelpSettings>("/help"), getSession()]);
  const help: HelpSettings = res.ok ? res.data : { faq: [] };
  const user = session?.user;

  return (
    <div className="flex flex-col gap-8">
      <header className="flex flex-col gap-2">
        <h1 className="text-2xl font-semibold tracking-tight md:text-3xl">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
      </header>

      {(help.chat_key || help.contact_email) && (
        <div className="flex flex-wrap gap-3">
          {help.chat_key && (
            <a
              href={`/embed/chat/${encodeURIComponent(help.chat_key)}`}
              target="_blank"
              rel="noopener"
              className={buttonVariants()}
            >
              <MessageCircle aria-hidden="true" className="size-4" />
              {t("chat")}
            </a>
          )}
          {help.contact_email && (
            <a
              href={`mailto:${help.contact_email}`}
              className={buttonVariants({ variant: "outline" })}
            >
              <Mail aria-hidden="true" className="size-4" />
              {help.contact_email}
            </a>
          )}
        </div>
      )}

      <section aria-labelledby="faq" className="flex flex-col gap-3">
        <h2 id="faq" className="text-lg font-semibold">
          {t("faq")}
        </h2>
        {help.faq.length === 0 ? (
          <p className="text-text-muted">{t("faqEmpty")}</p>
        ) : (
          <div className="rounded-ui border-border bg-surface divide-border divide-y border">
            {help.faq.map((f, i) => (
              <details key={i} className="group">
                <summary className="hover:bg-surface-muted flex min-h-11 cursor-pointer list-none items-center justify-between gap-3 px-4 py-3 font-medium [&::-webkit-details-marker]:hidden">
                  {pickText(f.question, locale)}
                  <ChevronDown
                    aria-hidden="true"
                    className="size-4 shrink-0 transition-transform group-open:rotate-180"
                  />
                </summary>
                <p className="text-text-muted px-4 pb-4 whitespace-pre-line">
                  {pickText(f.answer, locale)}
                </p>
              </details>
            ))}
          </div>
        )}
      </section>

      <section aria-labelledby="contact" className="flex flex-col gap-3">
        <h2 id="contact" className="text-lg font-semibold">
          {t("contact")}
        </h2>
        <p className="text-text-muted max-w-prose">{t("contactIntro")}</p>
        <p className="text-sm">
          <a href="?topic=feedback#contact" className="text-primary underline underline-offset-4">
            {t("feedbackLink")}
          </a>
        </p>
        <div className="rounded-ui border-border bg-surface border p-4 md:p-6">
          <ContactForm
            name={user?.display_name ?? ""}
            email={user?.email ?? ""}
            {...(topic ? { topic } : {})}
          />
        </div>
      </section>
    </div>
  );
}
