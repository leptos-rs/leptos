@check_pr_5075
Feature: Check that PR 5075 does not regress

	Scenario: A `Suspend` that is cleaned up as soon as it has loaded is not rendered
		Given I load the path /5075/suspend
		When I wait 500ms
		And I click the button load
		And I wait 200ms
		Then I see shown has the text false
		And I see late has the text false
