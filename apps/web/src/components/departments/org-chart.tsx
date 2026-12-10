import { MemberAvatar } from "@/components/agents/member-avatar";
import Link from "next/link";

import type { DepartmentMember } from "@/lib/types";

/** Members as a tree: each under the member they report to. */
export function OrgChart({
  members,
  agentHref,
  leadLabel,
}: {
  members: DepartmentMember[];
  agentHref: (agentId: string) => string;
  leadLabel: string;
}) {
  const ids = new Set(members.map((m) => m.agent_id));
  const children = new Map<string | null, DepartmentMember[]>();
  for (const m of members) {
    const parent = m.reports_to && ids.has(m.reports_to) ? m.reports_to : null;
    children.set(parent, [...(children.get(parent) ?? []), m]);
  }

  function branch(parent: string | null, depth: number, seen: Set<string>) {
    const list = (children.get(parent) ?? []).filter((m) => !seen.has(m.agent_id));
    if (list.length === 0) return null;
    return (
      <ul
        className={
          depth === 0
            ? "flex flex-col gap-2"
            : "border-border ms-4 flex flex-col gap-2 border-s ps-4"
        }
      >
        {list.map((m) => {
          const next = new Set(seen).add(m.agent_id);
          return (
            <li key={m.agent_id} className="flex flex-col gap-2">
              <div className="flex items-start gap-3">
                <MemberAvatar id={m.agent_id} name={m.agent_name} />
                <div className="flex min-w-0 flex-col">
                  <Link
                    href={agentHref(m.agent_id)}
                    className="text-primary w-fit font-medium break-words underline-offset-4 hover:underline"
                  >
                    {m.agent_name}
                  </Link>
                  <span className="text-text-muted text-sm break-words">
                    {[
                      m.title || m.agent_role,
                      depth === 0 && children.has(m.agent_id) ? leadLabel : "",
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
                </div>
              </div>
              {branch(m.agent_id, depth + 1, next)}
            </li>
          );
        })}
      </ul>
    );
  }

  return branch(null, 0, new Set());
}
