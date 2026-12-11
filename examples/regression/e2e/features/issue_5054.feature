@check_issue_5054
Feature: Check that issue 5054 does not regress

	Scenario: A hydrated fallback still reacts after a query-only navigation
		Given I load the path /5054/missing?q=1
		When I wait 500ms
		And I click the button click
		And I select the link query
		And I wait 200ms
		And I click the button click
		Then I see result has the text q=2 clicks=2

	Scenario: A fallback built in the browser still reacts after a query-only navigation
		Given I see the app
		And I can access regression test 5054
		When I click the button click
		And I select the link query
		And I wait 200ms
		And I click the button click
		Then I see result has the text q=2 clicks=2
