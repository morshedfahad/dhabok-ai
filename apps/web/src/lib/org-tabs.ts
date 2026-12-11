/** Tabs this app has pages for, keyed by the API's navigation entries. */
const KNOWN = {
  workspaces: { path: "", label: "tabOverview", also: "/workspaces" },
  "module:agents": { path: "/agents", label: "tabAgents", also: "/customer-chat" },
  "module:knowledge": { path: "/knowledge", label: "tabKnowledge" },
  "module:workflows": { path: "/workflows", label: "tabWorkflows" },
  "module:tools": { path: "/connections", label: "tabConnections" },
  "module:monitoring": { path: "/monitoring", label: "tabMonitoring" },
  "module:workforce": {
    path: "/objectives",
    label: "tabWorkforce",
    also: ["/departments", "/artifacts", "/approvals", "/workforce-setup"],
  },
  "module:social": { path: "/social", label: "tabSocial" },
  "module:shop": { path: "/shop", label: "tabShop" },
  "module:markets": { path: "/markets", label: "tabMarkets" },
  members: { path: "/members", label: "tabMembers" },
  modules: { path: "/modules", label: "tabModules" },
  credits: { path: "/credits", label: "tabCredits" },
  audit: { path: "/audit", label: "tabAudit" },
} as const;

export type OrgTabLabel = (typeof KNOWN)[keyof typeof KNOWN]["label"];

/** Used when the menu can't be loaded: every page still checks access itself. */
export const fallbackEntries = ["workspaces", "members", "modules", "audit"];

export interface OrgTab {
  href: string;
  label: OrgTabLabel;
  match: (pathname: string) => boolean;
}

/**
 * The organization's tabs, in the API's order. Entries this app has no page
 * for yet (for example a module that ships in a later version) are skipped.
 */
export function orgTabs(tenantId: string, entries: readonly string[]): OrgTab[] {
  const base = `/orgs/${tenantId}`;
  return entries.flatMap((key) => {
    if (!Object.hasOwn(KNOWN, key)) return [];
    const k = KNOWN[key as keyof typeof KNOWN];
    const href = `${base}${k.path}`;
    const also: string[] =
      "also" in k ? (Array.isArray(k.also) ? k.also : [k.also]).map((p) => `${base}${p}`) : [];
    return [
      {
        href,
        label: k.label,
        match: (p: string) =>
          k.path === ""
            ? p === base || also.some((a) => p.startsWith(a))
            : p === href ||
              p.startsWith(`${href}/`) ||
              also.some((a) => p === a || p.startsWith(`${a}/`)),
      },
    ];
  });
}
