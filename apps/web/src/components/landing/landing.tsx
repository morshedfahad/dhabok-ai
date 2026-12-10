import {
  ArrowRight,
  BookOpen,
  CheckCircle2,
  GraduationCap,
  Languages,
  MessageCircle,
  ShieldCheck,
  ShoppingBag,
  Stethoscope,
  Store,
  Users,
} from "lucide-react";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { buttonVariants } from "@dhabok/ui/button";
import { LogoMark } from "@dhabok/ui/logo-mark";
import { getSite } from "@/lib/site";

const BUSINESSES = [
  { key: "coaching", Icon: GraduationCap },
  { key: "shop", Icon: ShoppingBag },
  { key: "clinic", Icon: Stethoscope },
  { key: "other", Icon: Store },
] as const;

const FEATURES = [
  { key: "team", Icon: Users },
  { key: "approve", Icon: ShieldCheck },
  { key: "documents", Icon: BookOpen },
  { key: "chat", Icon: MessageCircle },
  { key: "bangla", Icon: Languages },
] as const;

/** The public front page: what Dhabok does, for whom, how it works, how to start. */
export async function Landing() {
  const t = await getTranslations("landing");
  const { icon } = await getSite();
  return (
    <div className="flex flex-col gap-12">
      <section aria-labelledby="hero" className="flex flex-col gap-4 pt-2 md:pt-6">
        {icon.image ? null : (
          <>
            <LogoMark
              className="logo-light size-20 md:size-24"
              tile={icon.tile}
              accent={icon.accent}
              animated
            />
            <LogoMark
              className="logo-dark size-20 md:size-24"
              tile={icon.tileDark}
              accent={icon.accent}
              animated
            />
          </>
        )}
        <h1
          id="hero"
          className="max-w-2xl text-3xl font-semibold tracking-tight text-balance md:text-5xl"
        >
          {t("title")}
        </h1>
        <p className="text-text-muted max-w-prose text-lg">{t("lede")}</p>
        <div className="flex flex-col gap-3 sm:flex-row">
          <Link href="/sign-up" className={buttonVariants()}>
            {t("start")}
            <ArrowRight aria-hidden="true" className="size-4" />
          </Link>
          <Link href="/sign-in" className={buttonVariants({ variant: "outline" })}>
            {t("signIn")}
          </Link>
        </div>
        <div className="rounded-ui border-primary bg-surface mt-2 flex max-w-2xl flex-col gap-2 border-2 p-4">
          <p className="text-text-muted text-sm">{t("exampleLabel")}</p>
          <p className="font-medium">“{t("exampleAsk")}”</p>
          <p className="text-text-muted flex items-start gap-2 text-sm">
            <CheckCircle2 aria-hidden="true" className="text-success mt-0.5 size-4 shrink-0" />
            {t("exampleResult")}
          </p>
        </div>
      </section>

      <section aria-labelledby="how" className="flex flex-col gap-4">
        <h2 id="how" className="text-2xl font-semibold">
          {t("howTitle")}
        </h2>
        <ol className="grid gap-3 md:grid-cols-3">
          {(["ask", "plan", "done"] as const).map((k, i) => (
            <li
              key={k}
              className="rounded-ui border-border bg-surface flex flex-col gap-2 border p-4"
            >
              <span className="bg-primary text-primary-fg grid size-8 place-items-center rounded-full font-semibold">
                {i + 1}
              </span>
              <h3 className="font-semibold">{t(`how.${k}.title`)}</h3>
              <p className="text-text-muted text-sm">{t(`how.${k}.body`)}</p>
            </li>
          ))}
        </ol>
      </section>

      <section aria-labelledby="who" className="flex flex-col gap-4">
        <h2 id="who" className="text-2xl font-semibold">
          {t("whoTitle")}
        </h2>
        <ul className="grid gap-3 sm:grid-cols-2">
          {BUSINESSES.map(({ key, Icon }) => (
            <li key={key} className="rounded-ui border-border bg-surface flex gap-3 border p-4">
              <Icon aria-hidden="true" className="text-primary mt-0.5 size-6 shrink-0" />
              <div className="flex flex-col gap-1">
                <h3 className="font-semibold">{t(`who.${key}.title`)}</h3>
                <p className="text-text-muted text-sm">{t(`who.${key}.body`)}</p>
              </div>
            </li>
          ))}
        </ul>
      </section>

      <section aria-labelledby="what" className="flex flex-col gap-4">
        <h2 id="what" className="text-2xl font-semibold">
          {t("whatTitle")}
        </h2>
        <ul className="grid gap-x-6 gap-y-4 md:grid-cols-2">
          {FEATURES.map(({ key, Icon }) => (
            <li key={key} className="flex gap-3">
              <Icon aria-hidden="true" className="text-primary mt-0.5 size-5 shrink-0" />
              <div className="flex flex-col gap-1">
                <h3 className="font-semibold">{t(`what.${key}.title`)}</h3>
                <p className="text-text-muted text-sm">{t(`what.${key}.body`)}</p>
              </div>
            </li>
          ))}
        </ul>
      </section>

      <section
        aria-labelledby="cost"
        className="rounded-ui border-border bg-surface flex flex-col gap-3 border p-5 md:p-6"
      >
        <h2 id="cost" className="text-2xl font-semibold">
          {t("costTitle")}
        </h2>
        <p className="text-text-muted max-w-prose">{t("costBody")}</p>
        <div className="flex flex-col gap-3 sm:flex-row">
          <Link href="/sign-up" className={buttonVariants()}>
            {t("start")}
            <ArrowRight aria-hidden="true" className="size-4" />
          </Link>
          <Link href="/help" className={buttonVariants({ variant: "ghost" })}>
            {t("questions")}
          </Link>
        </div>
      </section>
    </div>
  );
}
