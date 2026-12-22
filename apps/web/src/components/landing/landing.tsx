import {
  ArrowRight,
  BookOpen,
  CalendarClock,
  Check,
  CheckCircle2,
  ChevronDown,
  Clock,
  Globe,
  GraduationCap,
  Headphones,
  KeyRound,
  Languages,
  LockKeyhole,
  Megaphone,
  MessageCircle,
  MessagesSquare,
  Mic,
  Package,
  ScrollText,
  ShieldCheck,
  ShoppingBag,
  Smartphone,
  Stethoscope,
  Store,
  Users,
  X,
} from "lucide-react";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { buttonVariants } from "@dhabok/ui/button";
import { LogoMark } from "@dhabok/ui/logo-mark";
import { getSite } from "@/lib/site";

import { SOLUTIONS } from "./solutions";

const CHANNELS = [
  { key: "web", Icon: Globe },
  { key: "phone", Icon: Smartphone },
  { key: "voice", Icon: Mic },
  { key: "chat", Icon: MessageCircle },
  { key: "inbox", Icon: MessagesSquare },
] as const;

const FEED = [
  { key: "hunter", state: "done" },
  { key: "writer", state: "done" },
  { key: "support", state: "working" },
  { key: "promoter", state: "approval" },
] as const;

const PILLARS = [
  { key: "where", Icon: MessagesSquare },
  { key: "alone", Icon: CalendarClock },
  { key: "together", Icon: Users },
  { key: "charge", Icon: ShieldCheck },
] as const;

const TEAMS = [
  { key: "marketing", Icon: Megaphone },
  { key: "support", Icon: Headphones },
  { key: "dropshipping", Icon: Package },
  { key: "education", Icon: GraduationCap },
  { key: "sales", Icon: Store },
  { key: "voice", Icon: Mic },
] as const;

const WHO_ICONS = {
  shop: ShoppingBag,
  coaching: GraduationCap,
  clinic: Stethoscope,
  dropshipping: Package,
} as const;

const TRUST = [
  { key: "private", Icon: LockKeyhole },
  { key: "approve", Icon: ShieldCheck },
  { key: "audit", Icon: ScrollText },
  { key: "signin", Icon: KeyRound },
  { key: "documents", Icon: BookOpen },
  { key: "bangla", Icon: Languages },
] as const;

const COMPARE = ["work", "time", "tools", "team", "memory"] as const;
const FAQ = ["what", "bangla", "safe", "cost", "skills", "start"] as const;

/** The public front page: what Dhabok's AI agents do, for whom, and how to start. */
export async function Landing() {
  const t = await getTranslations("landing");
  const { icon } = await getSite();
  return (
    <div className="flex flex-col gap-16 md:gap-20">
      {/* Hero */}
      <section
        aria-labelledby="hero"
        className="grid items-center gap-8 pt-2 md:pt-6 lg:grid-cols-[1.1fr_1fr]"
      >
        <div className="flex flex-col gap-5">
          {icon.image ? null : (
            <div className="flex items-center gap-3">
              <LogoMark
                className="logo-light size-14 md:size-16"
                tile={icon.tile}
                accent={icon.accent}
                animated
              />
              <LogoMark
                className="logo-dark size-14 md:size-16"
                tile={icon.tileDark}
                accent={icon.accent}
                animated
              />
              <span className="border-border bg-surface rounded-full border px-3 py-1 text-sm font-medium">
                {t("eyebrow")}
              </span>
            </div>
          )}
          <h1
            id="hero"
            className="max-w-2xl text-4xl font-semibold tracking-tight text-balance md:text-6xl"
          >
            {t("title")}
          </h1>
          <p className="text-text-muted max-w-prose text-lg md:text-xl">{t("lede")}</p>
          <div className="flex flex-col gap-3 sm:flex-row">
            <Link href="/sign-up" className={buttonVariants()}>
              {t("start")}
              <ArrowRight aria-hidden="true" className="size-4" />
            </Link>
            <Link href="/sign-in" className={buttonVariants({ variant: "outline" })}>
              {t("signIn")}
            </Link>
          </div>
          <p className="text-text-muted text-sm">{t("noCard")}</p>
        </div>

        {/* A glimpse of the team at work. */}
        <figure className="rounded-ui border-border bg-surface flex flex-col gap-3 border p-4 shadow-sm md:p-5">
          <figcaption className="flex items-center justify-between gap-3">
            <span className="font-semibold">{t("feed.title")}</span>
            <span className="text-success flex items-center gap-1.5 text-sm">
              <span aria-hidden="true" className="bg-success size-2 rounded-full" />
              {t("feed.live")}
            </span>
          </figcaption>
          <ul className="flex flex-col gap-2">
            {FEED.map(({ key, state }) => (
              <li
                key={key}
                className="rounded-ui bg-surface-muted flex items-start gap-3 p-3 text-sm"
              >
                <span
                  aria-hidden="true"
                  className="bg-primary text-primary-fg grid size-8 shrink-0 place-items-center rounded-full text-xs font-semibold"
                >
                  {t(`feed.${key}.initials`)}
                </span>
                <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="font-medium">{t(`feed.${key}.who`)}</span>
                  <span className="text-text-muted">{t(`feed.${key}.did`)}</span>
                </div>
                <span
                  className={
                    state === "approval"
                      ? "shrink-0 rounded-full bg-[#FBF8BE] px-2 py-0.5 text-xs font-medium text-[#234E70]"
                      : state === "working"
                        ? "text-primary flex shrink-0 items-center gap-1 text-xs"
                        : "text-success flex shrink-0 items-center gap-1 text-xs"
                  }
                >
                  {state === "done" ? <Check aria-hidden="true" className="size-3.5" /> : null}
                  {state === "working" ? <Clock aria-hidden="true" className="size-3.5" /> : null}
                  {t(`feed.state.${state}`)}
                </span>
              </li>
            ))}
          </ul>
        </figure>
      </section>

      {/* Channels */}
      <section aria-labelledby="channels" className="flex flex-col gap-4">
        <h2 id="channels" className="text-text-muted text-sm font-semibold tracking-wide uppercase">
          {t("channelsTitle")}
        </h2>
        <ul className="flex flex-wrap gap-2">
          {CHANNELS.map(({ key, Icon }) => (
            <li
              key={key}
              className="border-border bg-surface flex min-h-11 items-center gap-2 rounded-full border px-4 text-sm font-medium"
            >
              <Icon aria-hidden="true" className="text-primary size-4" />
              {t(`channels.${key}`)}
            </li>
          ))}
        </ul>
      </section>

      {/* What makes it different */}
      <section aria-labelledby="pillars" className="flex flex-col gap-6">
        <div className="flex max-w-2xl flex-col gap-2">
          <h2 id="pillars" className="text-3xl font-semibold tracking-tight text-balance">
            {t("pillarsTitle")}
          </h2>
          <p className="text-text-muted">{t("pillarsLede")}</p>
        </div>
        <ul className="grid gap-4 md:grid-cols-2">
          {PILLARS.map(({ key, Icon }) => (
            <li
              key={key}
              className="rounded-ui border-border bg-surface flex flex-col gap-3 border p-5 md:p-6"
            >
              <span className="rounded-ui grid size-11 place-items-center bg-[#FBF8BE] text-[#234E70]">
                <Icon aria-hidden="true" className="size-5" />
              </span>
              <h3 className="text-lg font-semibold">{t(`pillars.${key}.title`)}</h3>
              <p className="text-text-muted">{t(`pillars.${key}.body`)}</p>
            </li>
          ))}
        </ul>
      </section>

      {/* How it works */}
      <section aria-labelledby="how" className="flex flex-col gap-6">
        <h2 id="how" className="text-3xl font-semibold tracking-tight">
          {t("howTitle")}
        </h2>
        <ol className="grid gap-4 md:grid-cols-3">
          {(["ask", "plan", "done"] as const).map((k, i) => (
            <li
              key={k}
              className="rounded-ui border-border bg-surface flex flex-col gap-2 border p-5"
            >
              <span className="bg-primary text-primary-fg grid size-9 place-items-center rounded-full font-semibold">
                {i + 1}
              </span>
              <h3 className="font-semibold">{t(`how.${k}.title`)}</h3>
              <p className="text-text-muted text-sm">{t(`how.${k}.body`)}</p>
            </li>
          ))}
        </ol>
        <div className="rounded-ui border-primary bg-surface flex max-w-3xl flex-col gap-2 border-2 p-4">
          <p className="text-text-muted text-sm">{t("exampleLabel")}</p>
          <p className="font-medium">“{t("exampleAsk")}”</p>
          <p className="text-text-muted flex items-start gap-2 text-sm">
            <CheckCircle2 aria-hidden="true" className="text-success mt-0.5 size-4 shrink-0" />
            {t("exampleResult")}
          </p>
        </div>
      </section>

      {/* Ready-made teams */}
      <section aria-labelledby="teams" className="flex flex-col gap-6">
        <div className="flex max-w-2xl flex-col gap-2">
          <h2 id="teams" className="text-3xl font-semibold tracking-tight">
            {t("teamsTitle")}
          </h2>
          <p className="text-text-muted">{t("teamsLede")}</p>
        </div>
        <ul className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
          {TEAMS.map(({ key, Icon }) => (
            <li
              key={key}
              className="rounded-ui border-border bg-surface flex flex-col gap-2 border p-5"
            >
              <div className="flex items-center gap-2">
                <Icon aria-hidden="true" className="text-primary size-5" />
                <h3 className="font-semibold">{t(`teams.${key}.title`)}</h3>
              </div>
              <p className="text-text-muted text-sm">{t(`teams.${key}.roles`)}</p>
            </li>
          ))}
        </ul>
      </section>

      {/* For whom */}
      <section aria-labelledby="who" className="flex flex-col gap-6">
        <h2 id="who" className="text-3xl font-semibold tracking-tight">
          {t("whoTitle")}
        </h2>
        <ul className="grid gap-4 sm:grid-cols-2">
          {SOLUTIONS.map((key) => {
            const Icon = WHO_ICONS[key];
            return (
              <li key={key}>
                <Link
                  href={`/for/${key}`}
                  className="rounded-ui border-border bg-surface hover:border-primary focus-visible:outline-primary group flex h-full gap-3 border p-5 transition-colors"
                >
                  <Icon aria-hidden="true" className="text-primary mt-0.5 size-6 shrink-0" />
                  <span className="flex flex-col gap-1">
                    <span className="font-semibold">{t(`who.${key}.title`)}</span>
                    <span className="text-text-muted text-sm">{t(`who.${key}.body`)}</span>
                    <span className="text-primary mt-1 flex items-center gap-1 text-sm font-medium">
                      {t("who.more")}
                      <ArrowRight
                        aria-hidden="true"
                        className="size-4 transition-transform group-hover:translate-x-0.5 rtl:rotate-180"
                      />
                    </span>
                  </span>
                </Link>
              </li>
            );
          })}
        </ul>
      </section>

      {/* Chatbot vs agents */}
      <section aria-labelledby="compare" className="flex flex-col gap-6">
        <h2 id="compare" className="text-3xl font-semibold tracking-tight">
          {t("compareTitle")}
        </h2>
        {/* Scrolls sideways on small screens: focusable so the keyboard can scroll it. */}
        <div
          role="region"
          aria-labelledby="compare"
          tabIndex={0}
          className="rounded-ui border-border focus-visible:outline-primary overflow-x-auto border focus-visible:outline-2 focus-visible:outline-offset-2"
        >
          <table className="w-full min-w-[32rem] text-start text-sm">
            <thead className="bg-surface-muted">
              <tr>
                <th scope="col" className="p-3 text-start font-medium">
                  <span className="sr-only">{t("compare.topic")}</span>
                </th>
                <th scope="col" className="p-3 text-start font-medium">
                  {t("compare.chatbot")}
                </th>
                <th scope="col" className="text-primary p-3 text-start font-semibold">
                  {t("compare.dhabok")}
                </th>
              </tr>
            </thead>
            <tbody>
              {COMPARE.map((k) => (
                <tr key={k} className="border-border bg-surface border-t">
                  <th scope="row" className="p-3 text-start font-medium">
                    {t(`compare.${k}.topic`)}
                  </th>
                  <td className="text-text-muted p-3">
                    <span className="flex items-start gap-2">
                      <X aria-hidden="true" className="text-danger mt-0.5 size-4 shrink-0" />
                      {t(`compare.${k}.chatbot`)}
                    </span>
                  </td>
                  <td className="p-3">
                    <span className="flex items-start gap-2">
                      <Check aria-hidden="true" className="text-success mt-0.5 size-4 shrink-0" />
                      {t(`compare.${k}.dhabok`)}
                    </span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>

      {/* Trust */}
      <section aria-labelledby="trust" className="flex flex-col gap-6">
        <div className="flex max-w-2xl flex-col gap-2">
          <h2 id="trust" className="text-3xl font-semibold tracking-tight">
            {t("trustTitle")}
          </h2>
          <p className="text-text-muted">{t("trustLede")}</p>
        </div>
        <ul className="grid gap-x-8 gap-y-5 sm:grid-cols-2 lg:grid-cols-3">
          {TRUST.map(({ key, Icon }) => (
            <li key={key} className="flex gap-3">
              <Icon aria-hidden="true" className="text-primary mt-0.5 size-5 shrink-0" />
              <div className="flex flex-col gap-1">
                <h3 className="font-semibold">{t(`trust.${key}.title`)}</h3>
                <p className="text-text-muted text-sm">{t(`trust.${key}.body`)}</p>
              </div>
            </li>
          ))}
        </ul>
      </section>

      {/* Cost */}
      <section
        aria-labelledby="cost"
        className="rounded-ui border-border bg-surface flex flex-col gap-3 border p-5 md:p-8"
      >
        <h2 id="cost" className="text-3xl font-semibold tracking-tight">
          {t("costTitle")}
        </h2>
        <p className="text-text-muted max-w-prose">{t("costBody")}</p>
        <ul className="grid gap-2 sm:grid-cols-3">
          {(["one", "two", "three"] as const).map((k) => (
            <li key={k} className="flex items-start gap-2 text-sm">
              <Check aria-hidden="true" className="text-success mt-0.5 size-4 shrink-0" />
              {t(`cost.${k}`)}
            </li>
          ))}
        </ul>
      </section>

      {/* FAQ */}
      <section aria-labelledby="faq" className="flex flex-col gap-4">
        <h2 id="faq" className="text-3xl font-semibold tracking-tight">
          {t("faqTitle")}
        </h2>
        <div className="rounded-ui border-border divide-border bg-surface divide-y border">
          {FAQ.map((k) => (
            <details key={k} className="group">
              <summary className="flex min-h-11 cursor-pointer list-none items-center justify-between gap-3 p-4 font-medium">
                {t(`faq.${k}.q`)}
                <ChevronDown
                  aria-hidden="true"
                  className="size-4 shrink-0 transition-transform group-open:rotate-180"
                />
              </summary>
              <p className="text-text-muted px-4 pb-4 text-sm">{t(`faq.${k}.a`)}</p>
            </details>
          ))}
        </div>
      </section>

      {/* Closing call to action */}
      <section
        aria-labelledby="go"
        className="rounded-ui bg-primary text-primary-fg flex flex-col items-start gap-4 p-6 md:p-10"
      >
        <h2 id="go" className="max-w-2xl text-3xl font-semibold tracking-tight text-balance">
          {t("goTitle")}
        </h2>
        <p className="max-w-prose opacity-90">{t("goBody")}</p>
        <div className="flex flex-col gap-3 sm:flex-row">
          <Link
            href="/sign-up"
            className="rounded-ui inline-flex h-11 items-center justify-center gap-2 bg-[#FBF8BE] px-4 text-sm font-medium text-[#234E70] transition-opacity hover:opacity-90"
          >
            {t("start")}
            <ArrowRight aria-hidden="true" className="size-4" />
          </Link>
          <Link
            href="/help"
            className="inline-flex min-h-11 items-center px-2 font-medium underline-offset-4 hover:underline"
          >
            {t("questions")}
          </Link>
        </div>
      </section>
    </div>
  );
}
