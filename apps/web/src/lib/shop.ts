/** Shop: shapes from the API and small helpers for the shop pages. */

export interface ShopRights {
  read: boolean;
  orders: boolean;
  manage: boolean;
}

export interface ShopSettings {
  name: string;
  about: string;
  public_key: string;
  open: boolean;
  delivery_fee: string;
  contact_phone: string;
  cod_enabled: boolean;
  sslcommerz_enabled: boolean;
  sslcommerz_sandbox: boolean;
  sslcommerz_store_id: string | null;
  has_sslcommerz_secret: boolean;
  bkash_enabled: boolean;
  bkash_sandbox: boolean;
  bkash_app_key: string | null;
  has_bkash_secret: boolean;
}

export interface Product {
  id: string;
  name: string;
  description: string;
  price: string;
  stock: number | null;
  active: boolean;
  has_image: boolean;
  source: string;
  updated_at: string;
  supply?: Supply | null;
}

/** What a dropshipping supplier says about a product. */
export interface Supply {
  provider: "cj";
  supplier_product_id: string;
  variant_name: string;
  /** US dollars. */
  cost: string;
  shipping: string;
  logistic_name: string;
  shipping_days: string;
  supplier_stock: number | null;
  checked_at: string;
  last_error: string | null;
}

/** A connected dropshipping supplier. */
export interface Supplier {
  provider: "cj";
  usd_rate: string;
  markup_percent: number;
  ship_to: string;
  keep_prices: boolean;
  enabled: boolean;
  last_error: string | null;
  products: number;
  /** Send paid and cash-on-delivery orders that have a city. */
  auto_send: boolean;
  /** Pay for orders from the balance at the supplier, within the limits. */
  auto_pay: boolean;
  /** US dollars. */
  pay_order_limit: string;
  pay_day_limit: string;
  /** Agents add products without asking. */
  auto_add: boolean;
  /** Taka: dearer products an agent adds stay hidden for a person. */
  auto_add_max_price: string;
}

/** A product found at the supplier. */
export interface SupplierProduct {
  id: string;
  name: string;
  sku: string;
  image_url: string | null;
  cost: string | null;
  stock: number | null;
  price_before_shipping: string | null;
}

/** Supplier failures the shop page explains (`shop.dropship.errors.*`). */
export const SUPPLIER_ERRORS = [
  "credentials_rejected",
  "unreachable",
  "rate_limited",
  "supplier_error",
  "bad_response",
  "no_shipping",
  "already_added",
  "already_sent",
  "not_paid",
  "nothing_to_send",
  "order_closed",
  "supplier_off",
  "gone",
  "out_of_stock",
  "needs_review",
  "balance_low",
  "over_order_limit",
  "over_day_limit",
  "amount_unknown",
] as const;

/** The words for a supplier failure code. */
export function supplierError(code: string | null | undefined): string {
  return (SUPPLIER_ERRORS as readonly string[]).includes(code ?? "") ? (code as string) : "other";
}

/** `"$3.25"`. */
export function usd(amount: string): string {
  return `$${amount}`;
}

export interface StoreConnection {
  provider: "shopify" | "woocommerce";
  store_url: string;
  api_key: string | null;
  enabled: boolean;
  last_synced_at: string | null;
  last_error: string | null;
  products_seen: number;
}

export interface ShopPageData {
  rights: ShopRights;
  shop: ShopSettings | null;
  products: Product[];
  new_orders: number;
  connections: StoreConnection[];
  suppliers: Supplier[];
}

/** Sync failures the shop page explains (`shop.sync.errors.*`). */
export const SYNC_ERRORS = [
  "credentials_rejected",
  "unreachable",
  "blocked_address",
  "not_found",
  "rate_limited",
  "store_error",
  "bad_response",
] as const;

/** The words for a sync failure code. */
export function syncError(code: string | null | undefined): string {
  return (SYNC_ERRORS as readonly string[]).includes(code ?? "") ? (code as string) : "other";
}

export interface OrderItem {
  product_id: string | null;
  name: string;
  price: string;
  quantity: number;
}

export type OrderStatus = "new" | "confirmed" | "shipped" | "delivered" | "cancelled";
export type PaymentMethod = "cod" | "sslcommerz" | "bkash";

export interface ShopOrder {
  id: string;
  number: number;
  buyer_name: string;
  buyer_phone: string;
  buyer_email: string | null;
  address: string;
  city?: string | null;
  zip?: string | null;
  note: string;
  items: OrderItem[];
  subtotal: string;
  delivery: string;
  total: string;
  payment_method: PaymentMethod;
  payment_status: "unpaid" | "paid" | "failed";
  payment_reference: string | null;
  status: OrderStatus;
  paid_at: string | null;
  created_at: string;
  supplied_lines?: number;
  supplier_order?: SupplierOrder | null;
}

/** An order as sent to the dropshipping supplier. */
export interface SupplierOrder {
  provider: "cj";
  status: "sending" | "placed" | "shipped" | "delivered" | "failed" | "cancelled";
  supplier_order_id: string | null;
  supplier_status: string | null;
  track_number: string | null;
  tracking_url: string | null;
  logistic_name: string | null;
  ship_city: string;
  error: string | null;
  /** What the supplier charges, US dollars. */
  amount?: string | null;
  pay_status?: "paying" | "paid" | "failed" | null;
  pay_error?: string | null;
  updated_at: string;
}

export interface PublicProduct {
  id: string;
  name: string;
  description: string;
  price: string;
  available: boolean;
  stock: number | null;
  has_image: boolean;
}

export interface Storefront {
  name: string;
  about: string;
  contact_phone: string;
  open: boolean;
  currency: string;
  delivery_fee: string;
  payment_methods: PaymentMethod[];
  products: PublicProduct[];
}

export interface BuyerOrder {
  number: number;
  shop_name: string;
  shop_key: string;
  contact_phone: string;
  items: OrderItem[];
  subtotal: string;
  delivery: string;
  total: string;
  payment_method: PaymentMethod;
  payment_status: "unpaid" | "paid" | "failed";
  status: OrderStatus;
  created_at: string;
  track_number?: string | null;
  tracking_url?: string | null;
}

export const SHOP_TABS = ["orders", "products", "dropship", "settings"] as const;
export type ShopTab = (typeof SHOP_TABS)[number];

/** The tab asked for, or orders. */
export function pickShopTab(raw: string): ShopTab {
  return (SHOP_TABS as readonly string[]).includes(raw) ? (raw as ShopTab) : "orders";
}

/** What an order can move to next. */
export function nextStatuses(status: OrderStatus): OrderStatus[] {
  switch (status) {
    case "new":
      return ["confirmed", "cancelled"];
    case "confirmed":
      return ["shipped", "cancelled"];
    case "shipped":
      return ["delivered", "cancelled"];
    default:
      return [];
  }
}

/** `"120.50"` → 12050 poisha (0 for anything unreadable). */
export function toPoisha(price: string): number {
  const m = /^(\d{1,7})(?:\.(\d{1,2}))?$/.exec(price.trim());
  if (!m) return 0;
  return Number(m[1]) * 100 + Number((m[2] ?? "").padEnd(2, "0"));
}

/** 12050 → `"120.50"`. */
export function fromPoisha(poisha: number): string {
  return `${Math.floor(poisha / 100)}.${String(poisha % 100).padStart(2, "0")}`;
}

/** A price for people: `৳120.50` (`৳120` when whole), digits per locale. */
export function taka(price: string, locale: string): string {
  const n = toPoisha(price) / 100;
  return `৳${new Intl.NumberFormat(locale === "bn-BD" ? "bn-BD" : "en-IN", {
    minimumFractionDigits: Number.isInteger(n) ? 0 : 2,
    maximumFractionDigits: 2,
  }).format(n)}`;
}

/** A cart: product id → quantity. */
export type Cart = Record<string, number>;

/** The cart's lines that are still on sale, capped at what's in stock. */
export function cartLines(
  cart: Cart,
  products: readonly PublicProduct[],
): { product: PublicProduct; quantity: number }[] {
  return products.flatMap((product) => {
    const want = cart[product.id] ?? 0;
    if (want <= 0 || !product.available) return [];
    const quantity = Math.min(want, product.stock ?? 999, 999);
    return quantity > 0 ? [{ product, quantity }] : [];
  });
}

/** Subtotal, delivery and total of the cart, in poisha. */
export function cartTotals(
  cart: Cart,
  products: readonly PublicProduct[],
  deliveryFee: string,
): { subtotal: number; delivery: number; total: number; count: number } {
  const lines = cartLines(cart, products);
  const subtotal = lines.reduce((sum, l) => sum + toPoisha(l.product.price) * l.quantity, 0);
  const count = lines.reduce((sum, l) => sum + l.quantity, 0);
  const delivery = count > 0 ? toPoisha(deliveryFee) : 0;
  return { subtotal, delivery, total: subtotal + delivery, count };
}

/** Error codes the shop pages explain themselves (`shop.errors.*`). */
const KNOWN_ERRORS = [
  "name_invalid",
  "phone_invalid",
  "email_invalid",
  "address_invalid",
  "items_invalid",
  "items_unavailable",
  "payment_method_invalid",
  "price_invalid",
  "stock_invalid",
  "delivery_fee_invalid",
  "cod_enabled_no_payment_method",
  "sslcommerz_store_id_required",
  "sslcommerz_store_id_invalid",
  "sslcommerz_store_password_required",
  "bkash_app_key_required",
  "bkash_app_secret_required",
  "bkash_app_secret_all_three",
  "file_not_a_picture",
  "file_too_large",
] as const;
export type ShopError = (typeof KNOWN_ERRORS)[number];

/** The first field error the shop pages have their own words for. */
export function shopError(details: unknown): ShopError | null {
  const fields = (details as { fields?: { field?: string; code?: string }[] } | null)?.fields;
  for (const f of fields ?? []) {
    const hit = KNOWN_ERRORS.find((k) => k === `${f.field}_${f.code}`);
    if (hit) return hit;
  }
  return null;
}
