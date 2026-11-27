-- Invitation email, version 1. Placeholders: {{inviter_name}}, {{tenant_name}},
-- {{link}}, {{expires_days}}. Values are HTML-escaped in the HTML body.

INSERT INTO email_templates (key, locale, version, subject, body_text, body_html) VALUES
('invitation', 'en', 1,
 '{{inviter_name}} invited you to {{tenant_name}} on Dhabok AI',
 E'Hi,\n\n{{inviter_name}} invited you to join {{tenant_name}} on Dhabok AI. To accept, sign in or create an account with this email address, then open:\n\n{{link}}\n\nThe invitation works once and expires in {{expires_days}} days. If you weren''t expecting it, you can ignore this email.\n\nDhabok AI',
 '<p>Hi,</p><p>{{inviter_name}} invited you to join <strong>{{tenant_name}}</strong> on Dhabok AI. To accept, sign in or create an account with this email address.</p><p><a href="{{link}}">Accept the invitation</a></p><p>The invitation works once and expires in {{expires_days}} days. If you weren''t expecting it, you can ignore this email.</p><p>Dhabok AI</p>'),
('invitation', 'bn-BD', 1,
 '{{inviter_name}} আপনাকে Dhabok AI-তে {{tenant_name}}-এ আমন্ত্রণ জানিয়েছেন',
 E'শুভেচ্ছা,\n\n{{inviter_name}} আপনাকে Dhabok AI-তে {{tenant_name}}-এ যোগ দেওয়ার আমন্ত্রণ জানিয়েছেন। গ্রহণ করতে এই ইমেইল ঠিকানা দিয়ে সাইন ইন করুন বা অ্যাকাউন্ট খুলুন, তারপর এই লিংকটি খুলুন:\n\n{{link}}\n\nআমন্ত্রণটি একবারই কাজ করবে এবং {{expires_days}} দিন পর মেয়াদ শেষ হবে। আপনি এটি আশা না করে থাকলে এই ইমেইলটি উপেক্ষা করুন।\n\nDhabok AI',
 '<p>শুভেচ্ছা,</p><p>{{inviter_name}} আপনাকে Dhabok AI-তে <strong>{{tenant_name}}</strong>-এ যোগ দেওয়ার আমন্ত্রণ জানিয়েছেন। গ্রহণ করতে এই ইমেইল ঠিকানা দিয়ে সাইন ইন করুন বা অ্যাকাউন্ট খুলুন।</p><p><a href="{{link}}">আমন্ত্রণ গ্রহণ করুন</a></p><p>আমন্ত্রণটি একবারই কাজ করবে এবং {{expires_days}} দিন পর মেয়াদ শেষ হবে। আপনি এটি আশা না করে থাকলে এই ইমেইলটি উপেক্ষা করুন।</p><p>Dhabok AI</p>');
