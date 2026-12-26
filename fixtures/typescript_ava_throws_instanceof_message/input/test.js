import test from 'ava';
import {requireMapper} from './index.js';

test('requireMapper rejects a missing mapper', t => {
	t.throws(() => requireMapper(undefined), {instanceOf: TypeError, message: 'Mapper function is required'});
});
