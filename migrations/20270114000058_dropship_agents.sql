-- Dropshipping, step 3: agents can do the work. Two built-in tools act on
-- the organization's own connected supplier (CJ Dropshipping), as the
-- person the work runs for (their roles apply):
--
-- - `supplier_search`: find products, their cost and a price;
-- - `supplier_add`: put one in the shop. Every use waits for a person's
--   approval.
--
-- They do nothing until an organization connects a supplier. Two
-- capabilities provide them, and a "Dropshipping" department template
-- puts a small team together (staff can edit or archive it).
--
-- Additive only.

ALTER TABLE tools DROP CONSTRAINT tools_kind_check;
ALTER TABLE tools ADD CONSTRAINT tools_kind_check
    CHECK (kind IN ('http', 'google_calendar_events', 'google_drive_search', 'google_drive_read',
                    'browser_read', 'supplier_search', 'supplier_add'));

INSERT INTO tools (id, key, kind, name, summary, description, method, url_template, parameters,
                   enabled, requires_approval, sort_order)
VALUES
    (gen_random_uuid(), 'supplier_search', 'supplier_search',
     '{"en": "Find dropshipping products", "bn-BD": "ড্রপশিপিং পণ্য খোঁজা"}',
     '{"en": "Searches the organization''s CJ Dropshipping supplier for products, with cost and a suggested price.", "bn-BD": "প্রতিষ্ঠানের CJ Dropshipping সাপ্লায়ারে পণ্য খোঁজে, খরচ ও প্রস্তাবিত দামসহ।"}',
     'Searches the organization''s dropshipping supplier (CJ Dropshipping) for products matching English words. Returns up to 10 products with their id, name, cost in US dollars, stock and the shop price before shipping in taka. Use it to find products worth selling.',
     'GET', 'https://supplier.internal/search',
     '[{"name": "words", "type": "string", "description": "What to look for, in English, e.g. led strip.", "required": true}]',
     true, false, 120),
    (gen_random_uuid(), 'supplier_add', 'supplier_add',
     '{"en": "Add a dropshipping product", "bn-BD": "ড্রপশিপিং পণ্য যোগ করা"}',
     '{"en": "Puts a supplier''s product in the shop at the organization''s price. A person approves each one.", "bn-BD": "সাপ্লায়ারের পণ্য প্রতিষ্ঠানের দামে দোকানে যোগ করে। প্রতিটি একজন মানুষ অনুমোদন করেন।"}',
     'Puts a product from the organization''s dropshipping supplier in its shop, with the cheapest shipping to its buyers and its price rule (or the price given, in taka). Use the id from supplier_search. A person approves each one first.',
     'POST', 'https://supplier.internal/add',
     '[{"name": "supplier_product_id", "type": "string", "description": "The product id from supplier_search.", "required": true}, {"name": "price", "type": "string", "description": "Optional: the shop price in taka, e.g. 990.", "required": false}]',
     true, true, 121)
ON CONFLICT (key) DO NOTHING;

INSERT INTO capabilities (id, key, name, description, tool_ids, requires_approval, sort_order)
VALUES
    (gen_random_uuid(), 'commerce.find_products',
     '{"en": "Find products to sell", "bn-BD": "বিক্রির পণ্য খোঁজা"}',
     '{"en": "Searches the dropshipping supplier for products, costs and prices.", "bn-BD": "ড্রপশিপিং সাপ্লায়ারে পণ্য, খরচ ও দাম খোঁজে।"}',
     ARRAY(SELECT id FROM tools WHERE key = 'supplier_search'), false, 200),
    (gen_random_uuid(), 'commerce.add_products',
     '{"en": "Add products to the shop", "bn-BD": "দোকানে পণ্য যোগ করা"}',
     '{"en": "Puts supplier products in the shop; a person approves each one.", "bn-BD": "সাপ্লায়ারের পণ্য দোকানে যোগ করে; প্রতিটি একজন মানুষ অনুমোদন করেন।"}',
     ARRAY(SELECT id FROM tools WHERE key = 'supplier_add'), true, 210)
ON CONFLICT DO NOTHING;

INSERT INTO department_templates (id, name, description, roles, sort_order) VALUES
    (gen_random_uuid(), '{"en": "Dropshipping", "bn-BD": "ড্রপশিপিং"}',
     '{"en": "Finds products to sell, lists them in the shop and promotes them. CJ Dropshipping packs and ships to buyers.", "bn-BD": "বিক্রির পণ্য খোঁজে, দোকানে তোলে ও প্রচার করে। CJ Dropshipping প্যাক করে ক্রেতাকে পাঠায়।"}',
     '[{"name": "Store Manager", "role": "Dropshipping Store Manager", "goal": "Choose profitable products, set prices with a healthy margin and keep the shop up to date.", "background": "Runs an online shop that sells supplier products; checks cost, shipping time and margin before adding anything.", "capability_keys": ["planning.project", "commerce.add_products", "review.quality"]}, {"name": "Product Hunter", "role": "Product Researcher", "goal": "Find trending products buyers want, with good margin and reasonable shipping.", "background": "Researches what sells and compares supplier costs; reports clear shortlists with numbers.", "capability_keys": ["commerce.find_products", "research.web", "analysis.data"]}, {"name": "Listing Writer", "role": "Product Copywriter", "goal": "Write clear, honest product names and descriptions in Bangla and English.", "background": "Writes short, persuasive product pages without exaggeration.", "capability_keys": ["content.write", "content.translate"]}, {"name": "Promoter", "role": "Social Media Promoter", "goal": "Write posts that bring buyers to the shop.", "background": "Plans and writes social posts for new products.", "capability_keys": ["content.write", "planning.project"]}]',
     100);
