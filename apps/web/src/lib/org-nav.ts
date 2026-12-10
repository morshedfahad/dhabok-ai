/**
 * Every section of one organization, with an icon and a group, built from
 * the API's navigation entries (permissions and modules). The sidebar, the
 * phone bar, the menu sheet and search all read this one list.
 */

export type SectionIcon =
  | "overview"
  | "kotha"
  | "goals"
  | "approvals"
  | "files"
  | "teams"
  | "agents"
  | "customerChat"
  | "knowledge"
  | "workflows"
  | "markets"
  | "social"
  | "shop"
  | "connections"
  | "monitoring"
  | "members"
  | "credits"
  | "modules"
  | "audit";

export type SectionGroup = "work" | "build" | "manage";

export interface OrgSection {
  id: SectionIcon;
  /** Path under `/orgs/{id}`; "" is the organization's home. */
  path: string;
  group: SectionGroup;
  /** Other paths that belong to this section. */
  also?: readonly string[];
}

/** Sections per navigation entry, in the order shown. */
const BY_ENTRY: Record<string, readonly OrgSection[]> = {
  workspaces: [{ id: "overview", path: "", group: "work", also: ["/workspaces"] }],
  "module:workforce": [
    { id: "goals", path: "/objectives", group: "work", also: ["/workforce-setup"] },
    { id: "approvals", path: "/approvals", group: "work" },
    { id: "files", path: "/artifacts", group: "work" },
    { id: "teams", path: "/departments", group: "build" },
  ],
  "module:social": [{ id: "social", path: "/social", group: "work" }],
  "module:shop": [{ id: "shop", path: "/shop", group: "work" }],
  "module:markets": [{ id: "markets", path: "/markets", group: "work" }],
  "module:agents": [
    { id: "agents", path: "/agents", group: "build" },
    { id: "customerChat", path: "/customer-chat", group: "build" },
  ],
  "module:knowledge": [{ id: "knowledge", path: "/knowledge", group: "build" }],
  "module:workflows": [{ id: "workflows", path: "/workflows", group: "build" }],
  "module:tools": [{ id: "connections", path: "/connections", group: "build" }],
  "module:monitoring": [{ id: "monitoring", path: "/monitoring", group: "manage" }],
  members: [{ id: "members", path: "/members", group: "manage" }],
  credits: [{ id: "credits", path: "/credits", group: "manage" }],
  modules: [{ id: "modules", path: "/modules", group: "manage" }],
  audit: [{ id: "audit", path: "/audit", group: "manage" }],
};

/** Every member can talk to Kotha ko. */
const KOTHA: OrgSection = { id: "kotha", path: "/kotha-ko", group: "work" };

export const GROUPS: readonly SectionGroup[] = ["work", "build", "manage"];

/** The organization's sections, grouped in display order. */
export function orgSections(entries: readonly string[]): OrgSection[] {
  const found = entries.flatMap((e) => BY_ENTRY[e] ?? []);
  const out = [...found];
  const at = out.findIndex((s) => s.id === "overview");
  out.splice(at + 1, 0, KOTHA);
  return GROUPS.flatMap((g) => out.filter((s) => s.group === g));
}

/** The address of a section. */
export function sectionHref(orgId: string, section: OrgSection): string {
  return `/orgs/${orgId}${section.path}`;
}

/** True when `pathname` is in the section. */
export function inSection(orgId: string, section: OrgSection, pathname: string): boolean {
  const base = `/orgs/${orgId}`;
  if (section.path === "") {
    return (
      pathname === base || (section.also ?? []).some((a) => pathname.startsWith(`${base}${a}`))
    );
  }
  return [section.path, ...(section.also ?? [])].some(
    (p) => pathname === `${base}${p}` || pathname.startsWith(`${base}${p}/`),
  );
}

const UUID = /^\/orgs\/([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})(?:\/|$)/i;

/** The organization a page belongs to, if any. */
export function orgIdOf(pathname: string): string | null {
  return UUID.exec(pathname)?.[1] ?? null;
}

/** The phone bar's four places inside an organization, Kotha ko in the
 * middle (the fifth button is the menu). */
export function phoneBar(sections: readonly OrgSection[]): OrgSection[] {
  const want: SectionIcon[] = ["overview", "goals", "approvals"];
  const others = want.flatMap((id) => sections.filter((s) => s.id === id));
  // Without the AI workforce, fill with what the organization has.
  for (const s of sections) {
    if (others.length >= 3) break;
    if (s.id !== "kotha" && !others.includes(s)) others.push(s);
  }
  const bar = others.slice(0, 3);
  const kotha = sections.find((s) => s.id === "kotha");
  if (kotha) bar.splice(Math.min(2, bar.length), 0, kotha);
  return bar;
}

/** Items search can offer, filtered by what was typed (any word, any order). */
export function matches(label: string, query: string): boolean {
  const words = query.toLowerCase().trim().split(/\s+/).filter(Boolean);
  const hay = label.toLowerCase();
  return words.every((w) => hay.includes(w));
}
