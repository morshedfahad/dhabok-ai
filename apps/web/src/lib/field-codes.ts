import type { FieldCodes } from "@dhabok/ui/api-error";

/**
 * Field errors the site's forms show their own message for, on top of the
 * shared ones (`fieldErrors.<field>.<code>` in the catalogues).
 */
export const webFieldCodes: FieldCodes = {
  description: ["invalid"],
  frequency: ["invalid"],
  hour: ["invalid"],
  minute: ["invalid"],
  file: [
    "required",
    "type_not_allowed",
    "too_large",
    "storage_full",
    "unreadable",
    "no_text",
    "too_much_text",
  ],
  input: ["invalid"],
  instructions: ["required", "too_long", "invalid"],
  message: ["required", "too_long", "invalid"],
  model_id: ["invalid"],
  steps: ["required", "too_many", "instruction_required", "agent_missing", "invalid"],
  template_id: ["invalid"],
  timezone: ["invalid"],
  tool_ids: ["invalid", "too_many"],
  role: ["invalid", "not_allowed_for_workspace", "invalid_text"],
  goal: ["invalid_text", "invalid", "required"],
  autonomy: ["invalid"],
  budget: ["invalid", "required", "too_low"],
  background: ["invalid_text"],
  capability_keys: ["invalid"],
  weekday: ["invalid"],
  responsibilities: ["invalid"],
  reports_to: ["invalid", "cycle"],
  members: ["invalid", "too_many"],
  build_team: ["invalid"],
  title: ["invalid"],
  body: ["required", "invalid", "too_long"],
  monthly_limit: ["invalid"],
  agent_id: ["invalid", "stopped"],
  category: ["invalid"],
  note: ["invalid"],
  changes: ["invalid"],
};
