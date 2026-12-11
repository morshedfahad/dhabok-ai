import {
  Activity,
  Blocks,
  BookOpen,
  Bot,
  CheckCheck,
  Coins,
  FileText,
  LayoutDashboard,
  LineChart,
  Megaphone,
  MessagesSquare,
  Mic,
  Network,
  Plug,
  ScrollText,
  ShoppingBag,
  Target,
  Users,
  Workflow,
} from "lucide-react";

import type { SectionIcon as Name } from "@/lib/org-nav";

const icons = {
  overview: LayoutDashboard,
  kotha: Mic,
  goals: Target,
  approvals: CheckCheck,
  files: FileText,
  teams: Network,
  agents: Bot,
  customerChat: MessagesSquare,
  knowledge: BookOpen,
  workflows: Workflow,
  markets: LineChart,
  social: Megaphone,
  shop: ShoppingBag,
  connections: Plug,
  monitoring: Activity,
  members: Users,
  credits: Coins,
  modules: Blocks,
  audit: ScrollText,
} as const;

/** Decorative icon for an organization section; its label names it. */
export function SectionIcon({ name, className }: { name: Name; className?: string }) {
  const Icon = icons[name];
  return <Icon aria-hidden="true" focusable="false" className={className} />;
}
