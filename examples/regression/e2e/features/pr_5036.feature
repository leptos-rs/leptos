@check_pr_5036
Feature: Check that PR 5036 does not regress

	Scenario: A link clicked after Back and Forward updates the address bar
		Given I see the app
		And I can access regression test 5036
		When I select the link list
		And I wait 200ms
		And I select the link detail
		And I wait 200ms
		And I press the back button
		And I wait 200ms
		And I press the forward button
		And I wait 200ms
		And I select the link list
		And I wait 200ms
		Then I see the path is /5036/list
