package policy

import "errors"

var ErrLimit = errors.New("limit")

func Resolve(code int) (value *int, err error) {
	switch code {
	case 0:
		return nil, nil
	case 1:
		return nil, ErrLimit
	default:
		return &code, nil
	}
}
