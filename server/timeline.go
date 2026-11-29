// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"fmt"
	"math"
	"slices"
	"strings"
	"time"
)

// A claim's timeline is one bar per UTC day, drawn from the frozen ledger, the runs and the check results. Every
// day uses the same scale, so bar lengths compare across days.
type timelineDay struct {
	Name, From, To, Summary string
	Bars                    []timelineBar
	Marks                   []timelineMark
}

type timelineBar struct {
	Left, Width float64
	Kind, Title string
	Sampled     bool
}

type timelineMark struct {
	Left        float64
	Kind, Title string
}

const shortestScale = 3600

func clock(s int64) string { return time.Unix(s, 0).UTC().Format("15:04") }

func (c claimView) Timeline() []timelineDay {
	type piece struct {
		start, end int64
		kind       string
		sampled    bool
	}
	var pieces []piece
	for _, group := range c.RangeGroups {
		for _, part := range group.Ranges {
			kind := "inferred"
			if part.Human {
				kind = "supported"
			}
			pieces = append(pieces, piece{part.StartS, part.EndS, kind, part.Sample != ""})
		}
	}
	for _, run := range c.Runs {
		pieces = append(pieces, piece{run.StartS, run.EndS, "run", false})
	}
	slices.SortFunc(pieces, func(a, b piece) int { return int(a.start - b.start) })
	days := map[int64][]piece{}
	var order []int64
	scale := int64(shortestScale)
	for _, part := range pieces {
		day := utcDay(part.start)
		if len(days[day]) == 0 {
			order = append(order, day)
		}
		days[day] = append(days[day], part)
	}
	last := func(parts []piece) (end int64) {
		for _, part := range parts {
			end = max(end, part.end)
		}
		return end
	}
	for _, day := range order {
		scale = max(scale, last(days[day])-days[day][0].start)
	}
	percent := func(seconds int64) float64 { return math.Round(float64(seconds)*10000/float64(scale)) / 100 }
	result := make([]timelineDay, 0, len(order))
	for _, day := range order {
		parts := days[day]
		first, end := parts[0].start, last(parts)
		row := timelineDay{Name: time.Unix(day, 0).UTC().Format("Mon, Jan 02"), From: clock(first), To: clock(end) + " UTC"}
		totals := map[string]int64{}
		for _, part := range parts {
			totals[part.kind] += part.end - part.start
			title := fmt.Sprintf("%s – %s · %s", clock(part.start), clock(part.end),
				map[string]string{"supported": "editor-supported", "inferred": "inferred", "run": "unattended run"}[part.kind])
			if part.sampled {
				title += ", sampled"
			}
			row.Bars = append(row.Bars, timelineBar{percent(part.start - first), percent(part.end - part.start), part.kind, title, part.sampled})
		}
		var summary []string
		for _, kind := range []string{"supported", "inferred", "run"} {
			if totals[kind] > 0 {
				summary = append(summary, duration(totals[kind])+" "+map[string]string{"supported": "editor-supported", "inferred": "inferred", "run": "unattended"}[kind])
			}
		}
		for _, loop := range c.Loops {
			for _, run := range loop.Runs {
				if run.AtS >= first && run.AtS <= end {
					row.Marks = append(row.Marks, timelineMark{percent(run.AtS - first), run.Result,
						fmt.Sprintf("%s · %s %s", clock(run.AtS), loop.Tool, map[string]string{"fail": "failed", "pass": "passed", "ran": "ran"}[run.Result])})
				}
			}
		}
		if len(row.Marks) > 0 {
			summary = append(summary, fmt.Sprintf("%d check runs", len(row.Marks)))
		}
		row.Summary = row.Name + ": " + strings.Join(summary, ", ")
		result = append(result, row)
	}
	return result
}
