import { ArrowLeft, ArrowRight, Check, CheckCircle2, Users } from "lucide-react";
import type { Metadata } from "next";
import Link from "next/link";
import { notFound } from "next/navigation";
import { getTranslations } from "next-intl/server";

import { buttonVariants } from "@dhabok/ui/button";
import { loose } from "@dhabok/ui/i18n-dynamic";
import { isSolution } from "@/components/landing/solutions";

export const dynamic = "force-dynamic";

const TASKS = ["one", "two", "three", "four"] as const;
const ROLES = ["one", "two", "three"] as const;

export async function generateMetadata({
  params,
}: {
  params: Promise<{ slug: string }>;
}): Promise<Metadata> {
  const { slug } = await params;
  if (!isSolution(slug)) return {};
  const t = loose(await getTranslations("solutions"));
  return { title: t(`${slug}.title`), description: t(`${slug}.lede`) };
}

/** A landing page for one kind of business: what its AI team does. */
export default async function SolutionPage({ params }: { params: Promise<{ slug: string }> }) {
  const { slug } = await params;
  if (!isSolution(slug)) notFound();
  const all = await getTranslations("solutions");
  const t = loose(all);
  const k = (key: string) => t(`${slug}.${key}`);
  return (
    <div className="flex flex-col gap-14">
      <section aria-labelledby="hero" className="flex flex-col gap-5 pt-2 md:pt-6">
        <Link
          href="/"
          className="text-text-muted hover:text-text flex min-h-11 w-fit items-center gap-1 text-sm"
        >
          <ArrowLeft aria-hidden="true" className="size-4 rtl:rotate-180" />
          {all("back")}
        </Link>
        <p className="text-primary text-sm font-semibold tracking-wide uppercase">{k("eyebrow")}</p>
        <h1
          id="hero"
          className="max-w-3xl text-4xl font-semibold tracking-tight text-balance md:text-5xl"
        >
          {k("title")}
        </h1>
        <p className="text-text-muted max-w-prose text-lg">{k("lede")}</p>
        <div className="flex flex-col gap-3 sm:flex-row">
          <Link href="/sign-up" className={buttonVariants()}>
            {all("start")}
            <ArrowRight aria-hidden="true" className="size-4" />
          </Link>
          <Link href="/help" className={buttonVariants({ variant: "outline" })}>
            {all("questions")}
          </Link>
        </div>
      </section>

      <section aria-labelledby="tasks" className="flex flex-col gap-5">
        <h2 id="tasks" className="text-3xl font-semibold tracking-tight">
          {all("tasksTitle")}
        </h2>
        <ul className="grid gap-4 sm:grid-cols-2">
          {TASKS.map((n) => (
            <li
              key={n}
              className="rounded-ui border-border bg-surface flex flex-col gap-2 border p-5"
            >
              <h3 className="flex items-center gap-2 font-semibold">
                <Check aria-hidden="true" className="text-success size-5 shrink-0" />
                {k(`tasks.${n}.title`)}
              </h3>
              <p className="text-text-muted text-sm">{k(`tasks.${n}.body`)}</p>
            </li>
          ))}
        </ul>
      </section>

      <section aria-labelledby="team" className="flex flex-col gap-5">
        <h2 id="team" className="text-3xl font-semibold tracking-tight">
          {all("teamTitle")}
        </h2>
        <ul className="grid gap-4 md:grid-cols-3">
          {ROLES.map((n) => (
            <li
              key={n}
              className="rounded-ui border-border bg-surface flex flex-col gap-2 border p-5"
            >
              <span className="rounded-ui grid size-10 place-items-center bg-[#FBF8BE] text-[#234E70]">
                <Users aria-hidden="true" className="size-5" />
              </span>
              <h3 className="font-semibold">{k(`roles.${n}.name`)}</h3>
              <p className="text-text-muted text-sm">{k(`roles.${n}.does`)}</p>
            </li>
          ))}
        </ul>
      </section>

      <section
        aria-labelledby="example"
        className="rounded-ui border-primary bg-surface flex max-w-3xl flex-col gap-2 border-2 p-5"
      >
        <h2 id="example" className="text-text-muted text-sm font-medium">
          {all("exampleLabel")}
        </h2>
        <p className="text-lg font-medium">“{k("ask")}”</p>
        <p className="text-text-muted flex items-start gap-2 text-sm">
          <CheckCircle2 aria-hidden="true" className="text-success mt-0.5 size-4 shrink-0" />
          {k("result")}
        </p>
      </section>

      <section
        aria-labelledby="go"
        className="rounded-ui bg-primary text-primary-fg flex flex-col items-start gap-4 p-6 md:p-10"
      >
        <h2 id="go" className="max-w-2xl text-3xl font-semibold tracking-tight text-balance">
          {k("goTitle")}
        </h2>
        <Link
          href="/sign-up"
          className="rounded-ui inline-flex h-11 items-center justify-center gap-2 bg-[#FBF8BE] px-4 text-sm font-medium text-[#234E70] transition-opacity hover:opacity-90"
        >
          {all("start")}
          <ArrowRight aria-hidden="true" className="size-4" />
        </Link>
      </section>
    </div>
  );
}
