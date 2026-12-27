export function requireMapper(mapper) {
	if (typeof mapper !== 'function') {
		throw new TypeError('Mapper function required');
	}

	return mapper;
}
