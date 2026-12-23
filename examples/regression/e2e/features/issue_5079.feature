@check_issue_5079
Feature: Check that issue 5079 does not regress

	Scenario: A hydrated ErrorBoundary's children still react after an error is cleared
		Given I load the path /5079
		When I wait 500ms
		And I click the button count
		And I click the button fail
		And I wait 200ms
		And I click the button recover
		And I wait 200ms
		And I click the button count
		Then I see result has the text 2

	Scenario: An ErrorBoundary built in the browser still reacts after an error is cleared
		Given I see the app
		And I can access regression test 5079
		When I click the button count
		And I click the button fail
		And I wait 200ms
		And I click the button recover
		And I wait 200ms
		And I click the button count
		Then I see result has the text 2

	Scenario: Clearing a hydrated ErrorBoundary's error does not re-run the view around it
		Given I load the path /5079/outer
		When I wait 500ms
		And I click the button recover-outer
		And I wait 200ms
		Then I see outer-value has the text 1
		And I see runs has the text 1
