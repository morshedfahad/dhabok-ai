import type { FieldCodes } from "@dhabok/ui/api-error";

/**
 * Field errors the admin forms show their own message for, on top of the
 * shared ones (`fieldErrors.<field>.<code>` in the catalogues).
 */
export const adminFieldCodes: FieldCodes = {
  name: ["invalid", "missing_default_language"],
  description: ["invalid"],
  key: ["invalid"],
  modules: ["invalid"],
  status: ["invalid"],
  is_default: ["archived", "disabled"],
  endpoint: ["invalid"],
  api_version: ["invalid"],
  api_key: ["invalid", "required_for_new_endpoint"],
  deployment: ["invalid"],
  input_price: ["invalid"],
  output_price: ["invalid"],
  max_output_tokens: ["invalid"],
  credits_per_usd: ["invalid"],
  file_types: ["invalid"],
  max_file_mb: ["invalid"],
  storage_mb_per_org: ["invalid"],
  starting_credits: ["invalid"],
  amount: ["invalid"],
  reason: ["invalid", "required"],
  provider_id: ["invalid"],
  instructions: ["invalid"],
  model_id: ["invalid"],
  host: ["invalid"],
  port: ["invalid"],
  security: ["invalid", "insecure"],
  username: ["invalid"],
  password: ["invalid"],
  from: ["invalid"],
  subject: ["invalid", "unknown_placeholder"],
  body_text: ["invalid", "unknown_placeholder", "missing_link"],
  body_html: ["invalid", "unknown_placeholder", "missing_link"],
  primary_light: ["invalid", "low_contrast"],
  primary_dark: ["invalid", "low_contrast"],
  logo: ["unsupported_type", "too_large", "unsafe_svg"],
};
