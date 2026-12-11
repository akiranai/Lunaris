import test from 'node:test';
import assert from 'node:assert/strict';
import { miniRuleCheck } from '../js/lib/minirule.js';

test('nothing is said when both rules have a size, or the config could not be read', () => {
  assert.equal(miniRuleCheck(null), null);
  assert.equal(miniRuleCheck({ dials: 'sized', moon: 'sized', includes_unread: false }), null);
});

test('missing rules and rules without a size are named plainly', () => {
  assert.equal(miniRuleCheck({ dials: 'missing', moon: 'missing', includes_unread: false }), "Your desktop's config has no rule for the mini window yet, so it may open very large.");
  assert.equal(miniRuleCheck({ dials: 'no_size', moon: 'missing', includes_unread: false }), "In your desktop's config the rule for the four dials has no size, and there is no rule for the moon, so the mini window may open very large.");
  assert.equal(miniRuleCheck({ dials: 'no_size', moon: 'no_size', includes_unread: false }), "In your desktop's config the rule for either view has no size, so the mini window may open very large.");
  assert.match(miniRuleCheck({ dials: 'sized', moon: 'missing', includes_unread: true }), /no rule for the moon, so that view may open very large\..*other files, which Lunaris does not read/);
});
