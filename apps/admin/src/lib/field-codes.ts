import type { FieldCodes } from "@dhabok/ui/api-error";

/**
 * Field errors the admin forms show their own message for, on top of the
 * shared ones (`fieldErrors.<field>.<code>` in the catalogues).
 */
export const adminFieldCodes: FieldCodes = {
  name: ["invalid"],
  host: ["invalid"],
  port: ["invalid"],
  security: ["invalid", "insecure"],
  username: ["invalid"],
  password: ["invalid"],
  from: ["invalid"],
  subject: ["invalid", "unknown_placeholder"],
  body_text: ["invalid", "unknown_placeholder", "missing_link"],
  body_html: ["invalid", "unknown_placeholder", "missing_link"],
};
