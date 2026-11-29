@check_pr_5030
Feature: Check that PR 5030 does not regress

	Scenario: use_navigate while rendering on the server does not panic
		Given I load the path /5030/navigate
		When I wait 500ms
		Then I see the path is /5030/redirected
