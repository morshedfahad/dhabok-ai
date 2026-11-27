-- Version 1 of the authentication email templates, in English and Bangla.
-- Placeholders: {{display_name}}, {{link}}, {{expires_minutes}}.
-- Every placeholder value is HTML-escaped when the HTML body is rendered.
-- From Phase 4 these become dynamic configuration with their own lifecycle.

INSERT INTO email_templates (key, locale, version, subject, body_text, body_html) VALUES
('verify_email', 'en', 1,
 'Confirm your email for Dhabok AI',
 E'Hi {{display_name}},\n\nConfirm your email address to finish creating your Dhabok AI account:\n\n{{link}}\n\nThis link works once and expires in {{expires_minutes}} minutes. If you didn''t sign up, you can ignore this email.\n\nDhabok AI',
 '<p>Hi {{display_name}},</p><p>Confirm your email address to finish creating your Dhabok AI account.</p><p><a href="{{link}}">Confirm my email</a></p><p>This link works once and expires in {{expires_minutes}} minutes. If you didn''t sign up, you can ignore this email.</p><p>Dhabok AI</p>'),
('verify_email', 'bn-BD', 1,
 'Dhabok AI-এর জন্য আপনার ইমেইল নিশ্চিত করুন',
 E'প্রিয় {{display_name}},\n\nআপনার Dhabok AI অ্যাকাউন্ট তৈরি শেষ করতে ইমেইল ঠিকানাটি নিশ্চিত করুন:\n\n{{link}}\n\nলিংকটি একবারই কাজ করবে এবং {{expires_minutes}} মিনিট পর মেয়াদ শেষ হবে। আপনি সাইন আপ না করে থাকলে এই ইমেইলটি উপেক্ষা করুন।\n\nDhabok AI',
 '<p>প্রিয় {{display_name}},</p><p>আপনার Dhabok AI অ্যাকাউন্ট তৈরি শেষ করতে ইমেইল ঠিকানাটি নিশ্চিত করুন।</p><p><a href="{{link}}">ইমেইল নিশ্চিত করুন</a></p><p>লিংকটি একবারই কাজ করবে এবং {{expires_minutes}} মিনিট পর মেয়াদ শেষ হবে। আপনি সাইন আপ না করে থাকলে এই ইমেইলটি উপেক্ষা করুন।</p><p>Dhabok AI</p>'),

('reset_password', 'en', 1,
 'Reset your Dhabok AI password',
 E'Hi {{display_name}},\n\nSomeone asked to reset the password for your Dhabok AI account. To choose a new password, open:\n\n{{link}}\n\nThis link works once and expires in {{expires_minutes}} minutes. If you didn''t ask for this, ignore this email; your password stays the same.\n\nDhabok AI',
 '<p>Hi {{display_name}},</p><p>Someone asked to reset the password for your Dhabok AI account.</p><p><a href="{{link}}">Choose a new password</a></p><p>This link works once and expires in {{expires_minutes}} minutes. If you didn''t ask for this, ignore this email; your password stays the same.</p><p>Dhabok AI</p>'),
('reset_password', 'bn-BD', 1,
 'আপনার Dhabok AI পাসওয়ার্ড রিসেট করুন',
 E'প্রিয় {{display_name}},\n\nআপনার Dhabok AI অ্যাকাউন্টের পাসওয়ার্ড রিসেট করার অনুরোধ এসেছে। নতুন পাসওয়ার্ড বেছে নিতে এই লিংকটি খুলুন:\n\n{{link}}\n\nলিংকটি একবারই কাজ করবে এবং {{expires_minutes}} মিনিট পর মেয়াদ শেষ হবে। আপনি অনুরোধ না করে থাকলে এই ইমেইলটি উপেক্ষা করুন; আপনার পাসওয়ার্ড বদলাবে না।\n\nDhabok AI',
 '<p>প্রিয় {{display_name}},</p><p>আপনার Dhabok AI অ্যাকাউন্টের পাসওয়ার্ড রিসেট করার অনুরোধ এসেছে।</p><p><a href="{{link}}">নতুন পাসওয়ার্ড বেছে নিন</a></p><p>লিংকটি একবারই কাজ করবে এবং {{expires_minutes}} মিনিট পর মেয়াদ শেষ হবে। আপনি অনুরোধ না করে থাকলে এই ইমেইলটি উপেক্ষা করুন; আপনার পাসওয়ার্ড বদলাবে না।</p><p>Dhabok AI</p>'),

-- Sent when someone signs up with an email that already has an account, so
-- the sign-up response never reveals whether the account exists.
('account_exists', 'en', 1,
 'You already have a Dhabok AI account',
 E'Hi {{display_name}},\n\nSomeone tried to create a Dhabok AI account with this email address, but you already have one. If it was you, sign in, or reset your password here:\n\n{{link}}\n\nIf it wasn''t you, you can ignore this email.\n\nDhabok AI',
 '<p>Hi {{display_name}},</p><p>Someone tried to create a Dhabok AI account with this email address, but you already have one. If it was you, sign in, or reset your password.</p><p><a href="{{link}}">Reset my password</a></p><p>If it wasn''t you, you can ignore this email.</p><p>Dhabok AI</p>'),
('account_exists', 'bn-BD', 1,
 'আপনার ইতিমধ্যে একটি Dhabok AI অ্যাকাউন্ট আছে',
 E'প্রিয় {{display_name}},\n\nএই ইমেইল ঠিকানা দিয়ে কেউ একটি Dhabok AI অ্যাকাউন্ট খোলার চেষ্টা করেছে, কিন্তু আপনার অ্যাকাউন্ট আগে থেকেই আছে। আপনি নিজে হলে সাইন ইন করুন, অথবা এখানে পাসওয়ার্ড রিসেট করুন:\n\n{{link}}\n\nআপনি না হলে এই ইমেইলটি উপেক্ষা করুন।\n\nDhabok AI',
 '<p>প্রিয় {{display_name}},</p><p>এই ইমেইল ঠিকানা দিয়ে কেউ একটি Dhabok AI অ্যাকাউন্ট খোলার চেষ্টা করেছে, কিন্তু আপনার অ্যাকাউন্ট আগে থেকেই আছে। আপনি নিজে হলে সাইন ইন করুন, অথবা পাসওয়ার্ড রিসেট করুন।</p><p><a href="{{link}}">পাসওয়ার্ড রিসেট করুন</a></p><p>আপনি না হলে এই ইমেইলটি উপেক্ষা করুন।</p><p>Dhabok AI</p>'),

('password_changed', 'en', 1,
 'Your Dhabok AI password was changed',
 E'Hi {{display_name}},\n\nThe password for your Dhabok AI account was just changed, and every other session was signed out.\n\nIf you didn''t do this, reset your password now:\n\n{{link}}\n\nDhabok AI',
 '<p>Hi {{display_name}},</p><p>The password for your Dhabok AI account was just changed, and every other session was signed out.</p><p>If you didn''t do this, <a href="{{link}}">reset your password now</a>.</p><p>Dhabok AI</p>'),
('password_changed', 'bn-BD', 1,
 'আপনার Dhabok AI পাসওয়ার্ড বদলানো হয়েছে',
 E'প্রিয় {{display_name}},\n\nআপনার Dhabok AI অ্যাকাউন্টের পাসওয়ার্ড এইমাত্র বদলানো হয়েছে এবং অন্য সব সেশন থেকে সাইন আউট করা হয়েছে।\n\nআপনি এটি না করে থাকলে এখনই পাসওয়ার্ড রিসেট করুন:\n\n{{link}}\n\nDhabok AI',
 '<p>প্রিয় {{display_name}},</p><p>আপনার Dhabok AI অ্যাকাউন্টের পাসওয়ার্ড এইমাত্র বদলানো হয়েছে এবং অন্য সব সেশন থেকে সাইন আউট করা হয়েছে।</p><p>আপনি এটি না করে থাকলে <a href="{{link}}">এখনই পাসওয়ার্ড রিসেট করুন</a>।</p><p>Dhabok AI</p>');
