// SPDX-License-Identifier: AGPL-3.0-only
// Program credit, Tandem_Plan.md section 9.1. Tracked time never changes; credit weighs what a reviewer approves.
package main

import (
	"cmp"
	"fmt"
	"net/url"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
)

// A creditPolicy is frozen with each claim, so later rate changes never touch earlier claims. Rates are in
// basis points. Policy 0 is for claims frozen before work types: approved time counts in full.
type creditPolicy struct {
	Version                     int
	Human, Directed, Unattended int
}

// currentPolicy holds the plan's proposed pilot rates. The program sets production rates; change them as a new
// version.
var currentPolicy = creditPolicy{Version: 1, Human: 10_000, Directed: 5_000, Unattended: 1_000}

func (p creditPolicy) percent(rate int) string {
	return strconv.FormatFloat(float64(rate)/100, 'f', -1, 64) + "%"
}
func (p creditPolicy) HumanRate() string      { return p.percent(p.Human) }
func (p creditPolicy) DirectedRate() string   { return p.percent(p.Directed) }
func (p creditPolicy) UnattendedRate() string { return p.percent(p.Unattended) }
func (p creditPolicy) WorkTypes() bool        { return p.Version > 0 }

var workTypeNames = map[string]string{
	"human": "Human-led", "directed": "AI-directed", "unattended": "Unattended execution",
	"idle": "Idle or blocked", "context": "Needs context",
}

// A segment is one stretch a reviewer classified, from a frozen range or an opted-in unattended run.
type segment struct {
	StartS, EndS int64
	WorkType     string
	Run          bool
	Outcome      string
}

func (s segment) Seconds() int64    { return s.EndS - s.StartS }
func (s segment) Label() string     { return workTypeNames[s.WorkType] }
func (s segment) StartTime() string { return time.Unix(s.StartS, 0).UTC().Format("Jan 02, 15:04:05") }
func (s segment) EndTime() string   { return time.Unix(s.EndS, 0).UTC().Format("Jan 02, 15:04:05") }

// creditable work types hold the one award each instant can have.
func creditable(workType string) bool {
	return workType == "human" || workType == "directed" || workType == "unattended"
}

type creditTotals struct {
	Human, Directed, Unattended, Idle, Context int64
	policy                                     creditPolicy
}

// ApprovedHuman is the human work a reviewer accepted, whether the builder led it or directed AI doing it.
func (t creditTotals) ApprovedHuman() int64 { return t.Human + t.Directed }

// Credit weighs each type by its rate and rounds down once, over the whole claim.
func (t creditTotals) Credit() int64 {
	return (t.Human*int64(t.policy.Human) + t.Directed*int64(t.policy.Directed) + t.Unattended*int64(t.policy.Unattended)) / 10_000
}

func (t creditTotals) UnattendedCredit() string {
	return strconv.FormatFloat(float64(t.Unattended*int64(t.policy.Unattended))/10_000, 'f', -1, 64)
}

func totalCredit(segments []segment, policy creditPolicy) creditTotals {
	totals := creditTotals{policy: policy}
	for _, part := range segments {
		switch part.WorkType {
		case "human":
			totals.Human += part.Seconds()
		case "directed":
			totals.Directed += part.Seconds()
		case "unattended":
			totals.Unattended += part.Seconds()
		case "idle":
			totals.Idle += part.Seconds()
		case "context":
			totals.Context += part.Seconds()
		}
	}
	return totals
}

var splitPattern = regexp.MustCompile(`^(\d{1,6})\s*(s|m)?\s+(human|directed|unattended|idle|context)$`)

// splitRange reads a reviewer's split, in order from the start of the range: "3m human; 2m directed". Anything
// left over at the end gets no work type.
func splitRange(text string, start, end int64) ([]segment, error) {
	var segments []segment
	at := start
	for _, line := range strings.FieldsFunc(text, func(r rune) bool { return r == ';' || r == ',' || r == '\n' }) {
		line = strings.ToLower(strings.TrimSpace(line))
		if line == "" {
			continue
		}
		match := splitPattern.FindStringSubmatch(line)
		if match == nil {
			return nil, fmt.Errorf("%w: write each split as a length and a work type, such as 3m human", errReviewInput)
		}
		length, _ := strconv.ParseInt(match[1], 10, 64)
		if match[2] == "m" {
			length *= 60
		}
		if length <= 0 || at+length > end {
			return nil, fmt.Errorf("%w: a split runs past the end of its range", errReviewInput)
		}
		segments = append(segments, segment{StartS: at, EndS: at + length, WorkType: match[3]})
		at += length
	}
	if len(segments) == 0 {
		return nil, fmt.Errorf("%w: the split is empty", errReviewInput)
	}
	return segments, nil
}

type bounds struct {
	StartS, EndS int64
}

// A decisionInput is a reviewer's form: a work type or split per frozen range ("L3") and per unattended run
// ("R1"). "position" ticks, kept for whole-range approval, mean human-led.
type decisionInput struct {
	whole    map[int]bool
	types    map[string]string
	splits   map[string]string
	outcomes map[string]string
}

var decisionField = regexp.MustCompile(`^(type|split|outcome)-([LR])([1-9]\d{0,3})$`)

func readDecision(form url.Values) (decisionInput, error) {
	input := decisionInput{whole: map[int]bool{}, types: map[string]string{}, splits: map[string]string{}, outcomes: map[string]string{}}
	for _, value := range form["position"] {
		position, err := strconv.Atoi(value)
		if err != nil || position < 1 || position > maxClaimRanges || input.whole[position] {
			return input, errReviewInput
		}
		input.whole[position] = true
	}
	for name, values := range form {
		match := decisionField.FindStringSubmatch(name)
		if match == nil {
			continue
		}
		value := strings.TrimSpace(values[0])
		if len(values) != 1 {
			return input, errReviewInput
		}
		if value == "" {
			continue
		}
		key := match[2] + match[3]
		switch match[1] {
		case "type":
			input.types[key] = value
		case "split":
			input.splits[key] = value
		case "outcome":
			if !validNote(value) || len([]rune(value)) > 300 {
				return input, errReviewInput
			}
			input.outcomes[key] = value
		}
	}
	return input, nil
}

// segments applies a decision to the frozen ranges and unattended runs, in claim order.
func (d decisionInput) segments(policy creditPolicy, ranges, runs map[int]bounds) ([]segment, error) {
	used := map[string]bool{}
	var result []segment
	apply := func(key string, part bounds, run bool, whole bool) error {
		kind, split := d.types[key], d.splits[key]
		if whole {
			if kind != "" || split != "" {
				return fmt.Errorf("%w: choose a work type or tick the range, not both", errReviewInput)
			}
			kind = "human"
		}
		var parts []segment
		switch {
		case split != "":
			if kind != "" {
				return fmt.Errorf("%w: use either one work type or a split", errReviewInput)
			}
			var err error
			if parts, err = splitRange(split, part.StartS, part.EndS); err != nil {
				return err
			}
		case kind != "":
			parts = []segment{{StartS: part.StartS, EndS: part.EndS, WorkType: kind}}
		}
		for _, piece := range parts {
			allowed := piece.WorkType == "idle" || piece.WorkType == "context"
			if run {
				allowed = allowed || piece.WorkType == "unattended"
			} else {
				allowed = allowed || piece.WorkType == "human" || piece.WorkType == "directed"
			}
			if !policy.WorkTypes() {
				allowed = !run && piece.WorkType == "human"
			}
			if _, known := workTypeNames[piece.WorkType]; !known || !allowed {
				return fmt.Errorf("%w: that work type doesn't apply here", errReviewInput)
			}
			piece.Run = run
			if piece.WorkType == "unattended" {
				if piece.Outcome = d.outcomes[key]; piece.Outcome == "" {
					return fmt.Errorf("%w: record the project result that makes an unattended run eligible", errReviewInput)
				}
			}
			result = append(result, piece)
		}
		return nil
	}
	for position := 1; position <= len(ranges); position++ {
		key := "L" + strconv.Itoa(position)
		used[key] = true
		if err := apply(key, ranges[position], false, d.whole[position]); err != nil {
			return nil, err
		}
	}
	for position := 1; position <= len(runs); position++ {
		key := "R" + strconv.Itoa(position)
		used[key] = true
		if err := apply(key, runs[position], true, false); err != nil {
			return nil, err
		}
	}
	for position := range d.whole {
		if _, ok := ranges[position]; !ok {
			return nil, errReviewInput
		}
	}
	for _, fields := range []map[string]string{d.types, d.splits} {
		for key := range fields {
			if !used[key] {
				return nil, errReviewInput
			}
		}
	}
	return result, nil
}

// joined merges neighbouring stretches with the same decision, so a long claim reads as a few lines.
func joined(segments []segment) []segment {
	var result []segment
	for _, part := range segments {
		if n := len(result); n > 0 && result[n-1].EndS == part.StartS && result[n-1].WorkType == part.WorkType &&
			result[n-1].Run == part.Run && result[n-1].Outcome == part.Outcome {
			result[n-1].EndS = part.EndS
			continue
		}
		result = append(result, part)
	}
	return result
}

// without cuts every taken stretch out of the runs, keeping runs in order.
func without(runs, taken []bounds) []bounds {
	slices.SortFunc(taken, func(a, b bounds) int { return cmp.Compare(a.StartS, b.StartS) })
	var left []bounds
	for _, run := range runs {
		at := run.StartS
		for _, busy := range taken {
			if busy.EndS <= at || busy.StartS >= run.EndS {
				continue
			}
			if busy.StartS > at {
				left = append(left, bounds{at, busy.StartS})
			}
			at = busy.EndS
		}
		if at < run.EndS {
			left = append(left, bounds{at, run.EndS})
		}
	}
	return left
}

// duration writes seconds the way the review pages show them: 41m, 1h 5m, 4m 30s.
func duration(seconds int64) string {
	hours, minutes, rest := seconds/3600, seconds/60%60, seconds%60
	var parts []string
	if hours > 0 {
		parts = append(parts, fmt.Sprintf("%dh", hours))
	}
	if minutes > 0 {
		parts = append(parts, fmt.Sprintf("%dm", minutes))
	}
	if rest > 0 || len(parts) == 0 {
		parts = append(parts, fmt.Sprintf("%ds", rest))
	}
	return strings.Join(parts, " ")
}
