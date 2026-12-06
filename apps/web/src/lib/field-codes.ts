import type { FieldCodes } from "@dhabok/ui/api-error";

/**
 * Field errors the site's forms show their own message for, on top of the
 * shared ones (`fieldErrors.<field>.<code>` in the catalogues).
 */
export const webFieldCodes: FieldCodes = {
  description: ["invalid"],
  file: [
    "required",
    "type_not_allowed",
    "too_large",
    "storage_full",
    "unreadable",
    "no_text",
    "too_much_text",
  ],
  instructions: ["required", "too_long", "invalid"],
  message: ["required", "too_long", "invalid"],
  model_id: ["invalid"],
  template_id: ["invalid"],
};
