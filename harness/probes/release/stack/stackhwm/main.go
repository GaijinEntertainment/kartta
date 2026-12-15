// Command stackhwm measures the deepest stack each wire call takes on a Go cgo thread. Every call runs on a fresh
// thread the Go runtime starts, so its stack is the libc's default; the C wrapper paints the stack below itself, calls
// kartta_call, and scans up from the stack's low end for the first word the call changed.
// Since ADR 4.76, kartta_call runs each method on a thread of 8 MiB of its own, so the depth it finds is the caller's
// share, the about 2 KiB that ADR states; the method's own depth shows only on a checkout before that rule.
//
// Usage: stackhwm <root> <plan.jsonl>
//
// A plan line is {"label": L, "method": M, "params": P}; {"append": F}, which appends a newline to the file F so a
// later refresh reads it again; or {"deep": D} for generated calls: grep, glob or json for nested shapes, huge for flat
// and nested patterns up to a million parts, mainthread for one grep on the main thread, grepmax for each regex shape
// at 59, 124 and 249 levels. One TSV row per call: label, method, thread stack, bytes in use before the call, deepest
// bytes in use, percent of the thread stack, and the answer (ok or the error code) with its size. A row prints before
// the next call starts, so an overflow leaves the call that died as "running".
package main

/*
#cgo LDFLAGS: -lkartta_ffi -lm -ldl -lpthread
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include "kartta.h"

typedef struct {
	size_t stack, before, deepest;
} Mark;

#define PAINT 0xA5A5A5A5A5A5A5A5ULL

__attribute__((noinline)) static KarttaString marked(KarttaHandle *handle, const char *method, const uint8_t *params,
                                                     size_t len, Mark *mark) {
	pthread_attr_t attr;
	void *low = 0;
	size_t size = 0;
	pthread_getattr_np(pthread_self(), &attr);
	pthread_attr_getstack(&attr, &low, &size);
	pthread_attr_destroy(&attr);
	volatile uint64_t *word = (volatile uint64_t *)(((uintptr_t)low + 7) & ~(uintptr_t)7);
	uintptr_t here = (uintptr_t)__builtin_frame_address(0) - 1024;
	for (volatile uint64_t *at = word; (uintptr_t)at < here; at++) {
		*at = PAINT;
	}
	KarttaString answer = kartta_call(handle, method, params, len);
	while ((uintptr_t)word < here && *word == PAINT) {
		word++;
	}
	uintptr_t high = (uintptr_t)low + size;
	mark->stack = size;
	mark->before = high - here;
	mark->deepest = high - (uintptr_t)word;
	return answer;
}

__attribute__((noinline)) static void markedfree(KarttaHandle *handle, Mark *mark) {
	pthread_attr_t attr;
	void *low = 0;
	size_t size = 0;
	pthread_getattr_np(pthread_self(), &attr);
	pthread_attr_getstack(&attr, &low, &size);
	pthread_attr_destroy(&attr);
	volatile uint64_t *word = (volatile uint64_t *)(((uintptr_t)low + 7) & ~(uintptr_t)7);
	uintptr_t here = (uintptr_t)__builtin_frame_address(0) - 1024;
	for (volatile uint64_t *at = word; (uintptr_t)at < here; at++) {
		*at = PAINT;
	}
	kartta_free(handle);
	while ((uintptr_t)word < here && *word == PAINT) {
		word++;
	}
	mark->stack = size;
	mark->before = (uintptr_t)low + size - here;
	mark->deepest = (uintptr_t)low + size - (uintptr_t)word;
}
*/
import "C"

import (
	"bufio"
	"encoding/json"
	"fmt"
	"maps"
	"os"
	"runtime"
	"slices"
	"strings"
	"unsafe"
)

type step struct {
	Label  string          `json:"label"`
	Method string          `json:"method"`
	Params json.RawMessage `json:"params"`
	Deep   string          `json:"deep"`
	Append string          `json:"append"`
}

func init() { runtime.LockOSThread() }

func main() {
	root, err := json.Marshal(struct {
		Root string `json:"root"`
	}{os.Args[1]})
	if err != nil {
		panic(err)
	}
	var failure C.KarttaString
	handle := C.kartta_open((*C.uint8_t)(&root[0]), C.size_t(len(root)), &failure)
	if handle == nil {
		panic(C.GoStringN((*C.char)(unsafe.Pointer(failure.ptr)), C.int(failure.len)))
	}
	file, err := os.Open(os.Args[2])
	if err != nil {
		panic(err)
	}
	defer file.Close()
	lines := bufio.NewScanner(file)
	lines.Buffer(make([]byte, 1<<20), 1<<24)
	fmt.Println("label\tmethod\tstack\tbefore\tdeepest\tpercent\tanswer\tbytes")
	for lines.Scan() {
		var s step
		if err := json.Unmarshal(lines.Bytes(), &s); err != nil {
			panic(err)
		}
		if s.Append != "" {
			f, err := os.OpenFile(s.Append, os.O_APPEND|os.O_WRONLY, 0)
			if err != nil {
				panic(err)
			}
			if _, err := f.WriteString("\n"); err != nil {
				panic(err)
			}
			f.Close()
			continue
		}
		switch s.Deep {
		case "":
			probe(handle, s.Label, s.Method, s.Params)
		case "grep":
			deepGrep(handle, s.Label)
		case "glob":
			deepGlob(handle, s.Label)
		case "json":
			deepJSON(handle)
		case "huge":
			huge(handle)
		case "mainthread":
			pattern := strings.Repeat("(a|", 124) + "b" + strings.Repeat(")", 124)
			params, _ := json.Marshal(map[string]any{"patterns": []string{pattern}, "limit": 1})
			var mark C.Mark
			name := C.CString("grep")
			answer := C.marked(handle, name, (*C.uint8_t)(&params[0]), C.size_t(len(params)), &mark)
			C.free(unsafe.Pointer(name))
			text := C.GoStringN((*C.char)(unsafe.Pointer(answer.ptr)), C.int(answer.len))
			C.kartta_string_free(answer)
			fmt.Printf("main thread\tgrep\t%d\t%d\t%d\t%.1f\t%s\t%d\n", mark.stack, mark.before, mark.deepest,
				100*float64(mark.deepest)/float64(mark.stack), outcome(text), len(text))
		case "grepmax":
			for _, name := range slices.Sorted(maps.Keys(regexShapes)) {
				parts := regexShapes[name]
				for _, depth := range []int{59, 124, 249} {
					pattern := strings.Repeat(parts[0], depth) + "b" + strings.Repeat(parts[1], depth)
					params, err := json.Marshal(map[string]any{"patterns": []string{pattern}, "limit": 1})
					if err != nil {
						panic(err)
					}
					probe(handle, fmt.Sprintf("%s %s depth=%d", s.Label, name, depth), "grep", params)
				}
			}
		}
	}
	done := make(chan struct{})
	go func() {
		runtime.LockOSThread()
		var mark C.Mark
		C.markedfree(handle, &mark)
		fmt.Printf("free\tkartta_free\t%d\t%d\t%d\t%.1f\tok\t0\n", mark.stack, mark.before, mark.deepest,
			100*float64(mark.deepest)/float64(mark.stack))
		close(done)
	}()
	<-done
}

// probe runs one call on a fresh thread: a goroutine that dies locked takes its thread with it, and the main goroutine
// holds the main thread, whose stack is not the libc's thread default.
func probe(handle *C.KarttaHandle, label, method string, params []byte) string {
	fmt.Printf("%s\t%s\trunning\n", label, method)
	done := make(chan string)
	go func() {
		runtime.LockOSThread()
		var mark C.Mark
		name := C.CString(method)
		defer C.free(unsafe.Pointer(name))
		var at *C.uint8_t
		if len(params) > 0 {
			at = (*C.uint8_t)(&params[0])
		}
		answer := C.marked(handle, name, at, C.size_t(len(params)), &mark)
		text := C.GoStringN((*C.char)(unsafe.Pointer(answer.ptr)), C.int(answer.len))
		C.kartta_string_free(answer)
		code := outcome(text)
		fmt.Printf("%s\t%s\t%d\t%d\t%d\t%.1f\t%s\t%d\n", label, method, mark.stack, mark.before, mark.deepest,
			100*float64(mark.deepest)/float64(mark.stack), code, len(text))
		done <- code
	}()
	return <-done
}

func outcome(text string) string {
	var answer struct {
		Err *struct {
			Code string `json:"code"`
		} `json:"err"`
	}
	if err := json.Unmarshal([]byte(text), &answer); err != nil {
		return "undecodable"
	}
	if answer.Err != nil {
		return answer.Err.Code
	}
	return "ok"
}

var regexShapes = map[string][2]string{
	"alt":      {"(a|", ")"},
	"group":    {"(", ")"},
	"noncap":   {"(?:", ")"},
	"star":     {"(", ")*"},
	"plus":     {"(?:", ")+"},
	"opt":      {"(?:", ")?"},
	"concat":   {"(a", ")"},
	"flags":    {"(?i:", ")"},
	"class":    {"[", "]"},
	"classand": {"[a&&", "]"},
	"count":    {"(?:", "){1,2}"},
}

func deepGrep(handle *C.KarttaHandle, label string) {
	for _, name := range slices.Sorted(maps.Keys(regexShapes)) {
		parts := regexShapes[name]
		for _, insensitive := range []bool{false, true} {
			for _, patterns := range []int{1, 2} {
				for _, depth := range regexDepths {
					pattern := strings.Repeat(parts[0], depth) + "b" + strings.Repeat(parts[1], depth)
					list := []string{pattern, pattern + "c"}[:patterns]
					params, err := json.Marshal(map[string]any{
						"patterns": list, "case_insensitive": insensitive, "limit": 1,
					})
					if err != nil {
						panic(err)
					}
					at := fmt.Sprintf("%s %s i=%v n=%d depth=%d", label, name, insensitive, patterns, depth)
					if probe(handle, at, "grep", params) != "ok" {
						break
					}
				}
			}
		}
	}
}

var regexDepths = []int{8, 11, 14, 18, 23, 29, 37, 47, 59, 74, 93, 117, 124, 125, 147, 186, 233, 249, 250, 400, 2048}

var globShapes = map[string][2]string{
	"brace":    {"{a,", "}"},
	"nested":   {"{", "}"},
	"recurse":  {"**/", ""},
	"star":     {"*/", ""},
	"question": {"?", ""},
}

func deepGlob(handle *C.KarttaHandle, label string) {
	for _, name := range slices.Sorted(maps.Keys(globShapes)) {
		parts := globShapes[name]
		for depth := 8; depth <= 4096; depth += depth/4 + 1 {
			glob := strings.Repeat(parts[0], depth) + "b" + strings.Repeat(parts[1], depth)
			for _, call := range []struct {
				method string
				params map[string]any
			}{
				{"glob", map[string]any{"globs": []string{glob}, "limit": 1}},
				{"glob", map[string]any{"globs": []string{"**"}, "exclude": []string{glob}, "limit": 1}},
				{"fuzzy", map[string]any{"query": "a", "globs": []string{glob}, "limit": 1}},
				{"list", map[string]any{"collapse": []string{glob}, "limit": 1}},
				{"grep", map[string]any{"patterns": []string{"zzz"}, "globs": []string{glob}, "limit": 1}},
			} {
				params, err := json.Marshal(call.params)
				if err != nil {
					panic(err)
				}
				probe(handle, fmt.Sprintf("%s %s depth=%d", label, name, depth), call.method, params)
			}
		}
	}
}

// huge asks for lengths no real pattern has: a recursion that no limit bounds shows as a stack that grows with the
// depth.
func huge(handle *C.KarttaHandle) {
	for _, depth := range []int{10_000, 30_000, 100_000, 300_000, 1_000_000} {
		for _, call := range []struct {
			name, method, key, open, shut string
		}{
			{"flat alternation", "grep", "patterns", "a|", ""},
			{"flat concat", "grep", "patterns", "(?:a)", ""},
			{"flat glob", "glob", "globs", "a/", ""},
			{"brace glob", "glob", "globs", "{a,", "}"},
			{"bracket glob", "glob", "globs", "[", ""},
		} {
			text := strings.Repeat(call.open, depth) + "b" + strings.Repeat(call.shut, depth)
			params, err := json.Marshal(map[string]any{call.key: []string{text}, "limit": 1})
			if err != nil {
				panic(err)
			}
			probe(handle, fmt.Sprintf("huge %s depth=%d", call.name, depth), call.method, params)
		}
	}
}

func deepJSON(handle *C.KarttaHandle) {
	for _, depth := range []int{64, 126, 127, 128, 129, 1024} {
		nested := strings.Repeat("[", depth) + strings.Repeat("]", depth)
		probe(handle, fmt.Sprintf("json arrays depth=%d", depth), "version", []byte(nested))
		params := `{"patterns":` + nested + `}`
		probe(handle, fmt.Sprintf("json field depth=%d", depth), "grep", []byte(params))
		unknown := `{"patterns":["a"],"unknown":` + nested + `}`
		probe(handle, fmt.Sprintf("json unknown depth=%d", depth), "grep", []byte(unknown))
	}
}
