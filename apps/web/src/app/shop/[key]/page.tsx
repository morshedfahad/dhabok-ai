import { Phone } from "lucide-react";
import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { Storefront } from "@/components/shop/storefront";
import { apiGet } from "@/lib/server-api";
import type { Storefront as StorefrontData } from "@/lib/shop";

export const dynamic = "force-dynamic";

type Params = Promise<{ key: string }>;

const KEY = /^[A-Za-z0-9_-]{20,64}$/;

async function load(key: string) {
  return KEY.test(key) ? apiGet<StorefrontData>(`/public/shops/${key}`) : null;
}

export async function generateMetadata({ params }: { params: Params }): Promise<Metadata> {
  const { key } = await params;
  const t = await getTranslations("store");
  const res = await load(key);
  return { title: res?.ok ? res.data.name : t("unavailable") };
}

/** A shop's public storefront: no account needed to buy. */
export default async function ShopPage({ params }: { params: Params }) {
  const { key } = await params;
  const t = await getTranslations("store");
  const res = await load(key);
  if (!res?.ok) {
    return (
      <main className="bg-bg text-text flex min-h-dvh items-center justify-center p-6 text-center">
        <p className="text-text-muted">{t("unavailable")}</p>
      </main>
    );
  }
  const shop = res.data;
  return (
    <main className="bg-bg text-text min-h-dvh">
      <header className="border-border bg-surface border-b">
        <div className="mx-auto flex max-w-6xl flex-col gap-2 px-4 py-6 sm:px-6">
          <h1 className="text-2xl font-semibold">{shop.name}</h1>
          {shop.about ? <p className="text-text-muted max-w-prose">{shop.about}</p> : null}
          {shop.contact_phone ? (
            <a
              href={`tel:${shop.contact_phone.replace(/[^\d+]/g, "")}`}
              className="text-primary flex w-fit items-center gap-2 text-sm underline-offset-4 hover:underline"
            >
              <Phone aria-hidden="true" className="size-4" />
              {shop.contact_phone}
            </a>
          ) : null}
        </div>
      </header>
      <div className="mx-auto max-w-6xl px-4 py-6 sm:px-6">
        <Storefront shopKey={key} shop={shop} />
      </div>
    </main>
  );
}
