// SPDX-License-Identifier: AGPL-3.0-or-later

package apperr

import "fmt"

const (
	RetrySafe  = "safe"
	RetryNever = "never"
)

type Error struct {
	Code  string
	Msg   string
	Retry string
}

func (e *Error) Error() string { return "anyprofile:" + e.Code + ": " + e.Msg }

func (e *Error) Safe() *Error {
	e.Retry = RetrySafe
	return e
}

func (e *Error) Never() *Error {
	e.Retry = RetryNever
	return e
}

func New(code, msg string) *Error { return &Error{Code: code, Msg: msg} }

func Newf(code, format string, a ...any) *Error {
	return &Error{Code: code, Msg: fmt.Sprintf(format, a...)}
}

func NewRetryable(code, msg string) *Error { return New(code, msg).Safe() }

func NewfRetryable(code, format string, a ...any) *Error {
	return Newf(code, format, a...).Safe()
}
